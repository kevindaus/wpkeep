use std::{str::FromStr, sync::Arc};

use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;
use tokio::sync::Mutex;
use wpkeep_core::contracts::{
    Authentication, CredentialKind, CredentialRef, CredentialStore, CredentialVault, ErrorCode,
    Lease, Purpose, Result, SecretBytes, Signer, SiteId, UserAction, WpKeepError,
};

use crate::{
    Database,
    database::StorageError,
    encryption::{Encrypted, KEY_LENGTH, decrypt, encrypt, random_key},
    values::{from_word, time},
};

/// Keeps credentials encrypted in the database. Each site has its own key,
/// and the vault holds the keys.
pub struct EncryptedCredentials {
    database: Database,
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

    async fn key_or_new(&self, site: SiteId) -> Result<SecretBytes> {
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
}

#[async_trait]
impl Authentication for EncryptedCredentials {
    async fn signer(&self, _: CredentialRef, _: &Purpose) -> Result<Box<dyn Signer>> {
        // Only the agent adapter signs, and it arrives in Phase 4.
        Err(WpKeepError::harmless(
            ErrorCode::Unsupported,
            "WPKeep can't sign with this credential yet.",
        ))
    }

    async fn lease(&self, credential: CredentialRef, purpose: &Purpose) -> Result<Lease> {
        let row = self.row(purpose.site_id, credential).await?;
        let key = self.vault.get(row.site).await.map_err(|error| {
            if error.code == ErrorCode::CredentialNotFound {
                unreadable()
            } else {
                error
            }
        })?;
        if key.expose().len() != KEY_LENGTH {
            return Err(unreadable());
        }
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
