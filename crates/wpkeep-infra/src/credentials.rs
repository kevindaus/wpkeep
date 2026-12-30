use std::{str::FromStr, sync::Arc};

use async_trait::async_trait;
use ed25519_dalek::{Signer as _, SigningKey};
use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;
use tokio::sync::Mutex;
use wpkeep_core::contracts::{
    Authentication, CredentialKind, CredentialRef, CredentialStore, CredentialVault, ErrorCode,
    Lease, Purpose, Result, SecretBytes, SignatureAlgorithm, Signer, SiteId, UserAction,
    WpKeepError,
};

use crate::{
    Database,
    database::StorageError,
    encryption::{Encrypted, KEY_LENGTH, decrypt, encrypt, random_key},
    values::{from_word, time},
};

/// Ties WPKeep's own key to its place. See `context`.
const OWN_KEY: &str = "wpkeep-own-key-v1";

/// Keeps credentials encrypted in the database. Each site has its own key,
/// and the vault holds the keys.
pub struct EncryptedCredentials {
    pub(crate) database: Database,
    vault: Arc<dyn CredentialVault>,
    /// Stops two new credentials from each creating a key for the same site.
    creating_key: Mutex<()>,
}

struct Row {
    site: SiteId,
    kind: String,
    encrypted: Encrypted,
}

impl EncryptedCredentials {
    #[must_use]
    pub fn new(database: Database, vault: Arc<dyn CredentialVault>) -> Self {
        Self {
            database,
            vault,
            creating_key: Mutex::new(()),
        }
    }

    pub(crate) async fn key_or_new(&self, site: SiteId) -> Result<SecretBytes> {
        let _guard = self.creating_key.lock().await;
        match self.vault.get(site).await {
            Err(error) if error.code == ErrorCode::CredentialNotFound => {
                let key = random_key();
                self.vault
                    .put(site, SecretBytes::new(key.expose().to_vec()))
                    .await?;
                Ok(key)
            }
            other => other,
        }
    }

    /// The key for something that was encrypted before.
    pub(crate) async fn vault_key(&self, site: SiteId) -> Result<SecretBytes> {
        match self.vault.get(site).await {
            Ok(key) if key.expose().len() == KEY_LENGTH => Ok(key),
            Err(error) if error.code != ErrorCode::CredentialNotFound => Err(error),
            _ => Err(unreadable()),
        }
    }

    /// Reads a row, and refuses it when it belongs to another site.
    async fn row(&self, site: SiteId, credential: CredentialRef) -> Result<Row> {
        let row = self
            .database
            .with(move |sql| {
                let found = sql
                    .query_row(
                        "SELECT site_id, kind, nonce, value FROM credentials WHERE id = ?1",
                        [credential.to_string()],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Vec<u8>>(2)?,
                                row.get::<_, Vec<u8>>(3)?,
                            ))
                        },
                    )
                    .optional()?;
                found
                    .map(|(site, kind, nonce, value)| {
                        Ok(Row {
                            site: SiteId::from_str(&site).map_err(|_| StorageError::Format)?,
                            kind,
                            encrypted: Encrypted { nonce, value },
                        })
                    })
                    .transpose()
            })
            .await?
            .ok_or_else(not_found)?;

        if row.site == site {
            Ok(row)
        } else {
            tracing::warn!(%credential, %site, "credential requested for another site");
            Err(WpKeepError::harmless(
                ErrorCode::CredentialScopeMismatch,
                "This credential belongs to another site.",
            ))
        }
    }
}

#[async_trait]
impl CredentialStore for EncryptedCredentials {
    async fn add(
        &self,
        site: SiteId,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<CredentialRef> {
        let credential = CredentialRef::random();
        let kind = kind_name(kind)?;
        let key = self.key_or_new(site).await?;
        let encrypted = encrypt(&key, &context(site, credential, &kind), secret.expose())
            .map_err(|_| unreadable())?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "INSERT INTO credentials (id, site_id, kind, nonce, value, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        credential.to_string(),
                        site.to_string(),
                        kind,
                        encrypted.nonce,
                        encrypted.value,
                        time(OffsetDateTime::now_utc())?,
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(credential)
    }

    async fn replace(
        &self,
        site: SiteId,
        credential: CredentialRef,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<()> {
        self.row(site, credential).await?;
        let kind = kind_name(kind)?;
        let key = self.key_or_new(site).await?;
        let encrypted = encrypt(&key, &context(site, credential, &kind), secret.expose())
            .map_err(|_| unreadable())?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "UPDATE credentials SET kind = ?2, nonce = ?3, value = ?4, replaced_at = ?5
                     WHERE id = ?1",
                    params![
                        credential.to_string(),
                        kind,
                        encrypted.nonce,
                        encrypted.value,
                        time(OffsetDateTime::now_utc())?
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn remove(&self, site: SiteId, credential: CredentialRef) -> Result<()> {
        self.row(site, credential).await?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "DELETE FROM credentials WHERE id = ?1",
                    [credential.to_string()],
                )?;
                Ok(())
            })
            .await
    }

    async fn remove_site(&self, site: SiteId) -> Result<()> {
        // The key goes first. Without it, any copy of the rows is unreadable.
        self.vault.delete(site).await?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "DELETE FROM credentials WHERE site_id = ?1",
                    [site.to_string()],
                )?;
                Ok(())
            })
            .await
    }

    async fn own_key(&self) -> Result<Option<SecretBytes>> {
        let found = self
            .database
            .with(|sql| {
                Ok(sql
                    .query_row("SELECT nonce, value FROM own_key", [], |row| {
                        Ok(Encrypted {
                            nonce: row.get(0)?,
                            value: row.get(1)?,
                        })
                    })
                    .optional()?)
            })
            .await?;
        let Some(encrypted) = found else {
            return Ok(None);
        };
        let key = self.vault_key(no_site()?).await?;
        decrypt(&key, OWN_KEY, &encrypted)
            .map(Some)
            .map_err(|_| unreadable())
    }

    async fn save_own_key(&self, own_key: SecretBytes) -> Result<()> {
        let key = self.key_or_new(no_site()?).await?;
        let encrypted = encrypt(&key, OWN_KEY, own_key.expose()).map_err(|_| unreadable())?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "INSERT OR REPLACE INTO own_key (id, nonce, value) VALUES (1, ?1, ?2)",
                    params![encrypted.nonce, encrypted.value],
                )?;
                Ok(())
            })
            .await
    }
}

#[async_trait]
impl Authentication for EncryptedCredentials {
    async fn signer(
        &self,
        credential: CredentialRef,
        purpose: &Purpose,
    ) -> Result<Box<dyn Signer>> {
        let Lease { kind, secret } = self.open(credential, purpose).await?;
        if kind != CredentialKind::AgentSigningKey {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "WPKeep can't sign with this credential.",
            ));
        }
        let key = SigningKey::try_from(secret.expose()).map_err(|_| unreadable())?;
        Ok(Box::new(AgentKey(key)))
    }

    async fn lease(&self, credential: CredentialRef, purpose: &Purpose) -> Result<Lease> {
        let lease = self.open(credential, purpose).await?;
        if lease.kind == CredentialKind::AgentSigningKey {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This key can only sign, and is never handed out.",
            ));
        }
        Ok(lease)
    }
}

impl EncryptedCredentials {
    async fn open(&self, credential: CredentialRef, purpose: &Purpose) -> Result<Lease> {
        let row = self.row(purpose.site_id, credential).await?;
        let key = self.vault_key(row.site).await?;
        let kind = from_word(row.kind.clone()).map_err(|_| unreadable())?;
        let secret = decrypt(
            &key,
            &context(row.site, credential, &row.kind),
            &row.encrypted,
        )
        .map_err(|_| unreadable())?;
        Ok(Lease { kind, secret })
    }
}

/// Signs requests to one agent. The key is wiped when this is dropped.
struct AgentKey(SigningKey);

#[async_trait]
impl Signer for AgentKey {
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::Ed25519
    }

    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        Ok(self.0.sign(message).to_bytes().to_vec())
    }
}

/// Names the vault entry for WPKeep's own key. Real sites have random IDs, so
/// none can have this one.
pub(crate) fn no_site() -> Result<SiteId> {
    SiteId::from_str("00000000-0000-0000-0000-000000000000").map_err(|_| unreadable())
}

/// Ties an encrypted value to its place, so it cannot be moved to another row.
fn context(site: SiteId, credential: CredentialRef, kind: &str) -> String {
    format!("wpkeep-credential-v1\n{site}\n{credential}\n{kind}")
}

fn kind_name(kind: CredentialKind) -> Result<String> {
    match serde_json::to_value(kind) {
        Ok(serde_json::Value::String(name)) => Ok(name),
        _ => Err(unreadable()),
    }
}

fn not_found() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::CredentialNotFound,
        "The saved credential is missing. Enter it again.",
    )
    .with_action(UserAction::UpdateCredentials)
}

fn unreadable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::CredentialUnreadable,
        "WPKeep can't unlock the saved credential. Enter it again.",
    )
    .with_action(UserAction::UpdateCredentials)
}
