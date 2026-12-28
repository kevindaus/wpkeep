use std::sync::{Arc, Mutex, PoisonError};

use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use wpkeep_core::contracts::{
    CredentialVault, ErrorCode, Result, SecretBytes, SiteId, UserAction, VaultStatus, WpKeepError,
};
use zeroize::Zeroizing;

use crate::{
    Database,
    encryption::{Encrypted, KEY_LENGTH, decrypt, encrypt, random_key},
};

const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const SHORTEST: usize = 12;
const CHECK_CONTEXT: &str = "wpkeep-passphrase-check-v1";
const CHECK_TEXT: &[u8] = b"wpkeep";

/// For a Linux system without a vault. The user enters a passphrase each time
/// the app starts, and it protects the site keys in the database.
pub struct PassphraseVault {
    database: Database,
    key: Mutex<Option<Arc<SecretBytes>>>,
}

struct Settings {
    salt: Vec<u8>,
    memory_kib: u32,
    passes: u32,
    check: Encrypted,
}

impl PassphraseVault {
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self {
            database,
            key: Mutex::new(None),
        }
    }

    /// Whether the user has already chosen a passphrase.
    pub async fn is_set_up(&self) -> Result<bool> {
        Ok(self.settings().await?.is_some())
    }

    /// Chooses the passphrase the first time, and checks it after that.
    pub async fn unlock(&self, passphrase: SecretBytes) -> Result<()> {
        let key = if let Some(settings) = self.settings().await? {
            let key = derive(
                passphrase,
                settings.salt,
                settings.memory_kib,
                settings.passes,
            )
            .await?;
            decrypt(&key, CHECK_CONTEXT, &settings.check).map_err(|_| {
                WpKeepError::harmless(ErrorCode::VaultLocked, "That passphrase isn't right.")
                    .with_action(UserAction::UnlockVault)
            })?;
            key
        } else {
            self.set_up(passphrase).await?
        };
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(key));
        Ok(())
    }

    pub fn lock(&self) {
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    async fn set_up(&self, passphrase: SecretBytes) -> Result<SecretBytes> {
        if passphrase.expose().len() < SHORTEST {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                format!("Use at least {SHORTEST} characters."),
            ));
        }
        let salt = random_key().expose().to_vec();
        let key = derive(passphrase, salt.clone(), MEMORY_KIB, PASSES).await?;
        let check = encrypt(&key, CHECK_CONTEXT, CHECK_TEXT).map_err(|_| broken())?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "INSERT INTO passphrase VALUES (1, ?1, ?2, ?3, ?4, ?5)",
                    params![salt, MEMORY_KIB, PASSES, check.nonce, check.value],
                )?;
                Ok(())
            })
            .await?;
        Ok(key)
    }

    async fn settings(&self) -> Result<Option<Settings>> {
        self.database
            .with(|sql| {
                Ok(sql
                    .query_row(
                        "SELECT salt, memory_kib, passes, check_nonce, check_value FROM passphrase",
                        [],
                        |row| {
                            Ok(Settings {
                                salt: row.get(0)?,
                                memory_kib: row.get(1)?,
                                passes: row.get(2)?,
                                check: Encrypted {
                                    nonce: row.get(3)?,
                                    value: row.get(4)?,
                                },
                            })
                        },
                    )
                    .optional()?)
            })
            .await
    }

    fn key(&self) -> Result<Arc<SecretBytes>> {
        self.key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::VaultLocked,
                    "Enter your WPKeep passphrase to continue.",
                )
                .with_action(UserAction::UnlockVault)
            })
    }
}

#[async_trait]
impl CredentialVault for PassphraseVault {
    async fn status(&self) -> VaultStatus {
        if self.key().is_ok() {
            VaultStatus::Ready
        } else {
            VaultStatus::Locked
        }
    }

    async fn put(&self, site: SiteId, key: SecretBytes) -> Result<()> {
        let encrypted =
            encrypt(self.key()?.as_ref(), &context(site), key.expose()).map_err(|_| broken())?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "INSERT OR REPLACE INTO passphrase_keys VALUES (?1, ?2, ?3)",
                    params![site.to_string(), encrypted.nonce, encrypted.value],
                )?;
                Ok(())
            })
            .await
    }

    async fn get(&self, site: SiteId) -> Result<SecretBytes> {
        let key = self.key()?;
        let encrypted = self
            .database
            .with(move |sql| {
                Ok(sql
                    .query_row(
                        "SELECT nonce, value FROM passphrase_keys WHERE site_id = ?1",
                        [site.to_string()],
                        |row| {
                            Ok(Encrypted {
                                nonce: row.get(0)?,
                                value: row.get(1)?,
                            })
                        },
                    )
                    .optional()?)
            })
            .await?
            .ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::CredentialNotFound,
                    "There is no saved key for this site.",
                )
            })?;
        decrypt(&key, &context(site), &encrypted).map_err(|_| broken())
    }

    async fn delete(&self, site: SiteId) -> Result<()> {
        self.key()?;
        self.database
            .with(move |sql| {
                sql.execute(
                    "DELETE FROM passphrase_keys WHERE site_id = ?1",
                    [site.to_string()],
                )?;
                Ok(())
            })
            .await
    }
}

fn context(site: SiteId) -> String {
    format!("wpkeep-site-key-v1\n{site}")
}

/// Slow and memory-hungry on purpose, so that guessing is too.
async fn derive(
    passphrase: SecretBytes,
    salt: Vec<u8>,
    memory_kib: u32,
    passes: u32,
) -> Result<SecretBytes> {
    tokio::task::spawn_blocking(move || {
        let params = Params::new(memory_kib, passes, 1, Some(KEY_LENGTH)).map_err(|_| broken())?;
        let mut key = Zeroizing::new(vec![0; KEY_LENGTH]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.expose(), &salt, &mut key)
            .map_err(|_| broken())?;
        Ok(SecretBytes::new(std::mem::take(&mut *key)))
    })
    .await
    .unwrap_or_else(|_| Err(broken()))
}

fn broken() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::VaultUnavailable,
        "WPKeep can't use its protected storage.",
    )
}
