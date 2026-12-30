use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{AdapterKind, CredentialRef, ProfileId, Result, SecretBytes, SiteId};

/// Who is asking for a credential, and for which site. A credential that
/// belongs to another site is refused with `CREDENTIAL_SCOPE_MISMATCH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Purpose {
    pub site_id: SiteId,
    pub profile_id: ProfileId,
    pub adapter: AdapterKind,
}

/// Turns a credential reference into something an adapter can use.
#[async_trait]
pub trait Authentication: Send + Sync {
    /// Preferred. The adapter can sign with the key but never sees it.
    async fn signer(&self, credential: CredentialRef, purpose: &Purpose)
    -> Result<Box<dyn Signer>>;

    /// For passwords, and for keys that a library must read itself. The
    /// secret is wiped when the returned value is dropped.
    async fn lease(&self, credential: CredentialRef, purpose: &Purpose) -> Result<Lease>;
}

/// A secret, and what kind it is. A site may use a password or a key, and an
/// adapter must not have to guess which.
#[derive(Debug)]
pub struct Lease {
    pub kind: CredentialKind,
    pub secret: SecretBytes,
}

impl Lease {
    /// Gives access to the secret. Keep the borrow short, and never log it.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.secret.expose()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureAlgorithm {
    Ed25519,
}

#[async_trait]
pub trait Signer: Send + Sync {
    fn algorithm(&self) -> SignatureAlgorithm;
    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    Password,
    SshPrivateKey,
    KeyPassphrase,
    AgentSigningKey,
}

/// Saves, replaces and removes credentials. Adapters never receive this.
#[async_trait]
pub trait CredentialStore: Send + Sync {
    async fn add(
        &self,
        site: SiteId,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<CredentialRef>;

    /// Swaps the secret behind an existing reference. The kind may change,
    /// for example from a password to a key.
    async fn replace(
        &self,
        site: SiteId,
        credential: CredentialRef,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<()>;

    async fn remove(&self, site: SiteId, credential: CredentialRef) -> Result<()>;

    /// Removes every credential of a site and the key that encrypted them.
    async fn remove_site(&self, site: SiteId) -> Result<()>;

    /// WPKeep's own private key, which it sets up on servers. It belongs to no
    /// site. Each site that uses it gets a copy as its credential, so that the
    /// rule about other sites' credentials has no exception.
    async fn own_key(&self) -> Result<Option<SecretBytes>>;

    /// Saves WPKeep's own key, or replaces it.
    async fn save_own_key(&self, key: SecretBytes) -> Result<()>;
}
