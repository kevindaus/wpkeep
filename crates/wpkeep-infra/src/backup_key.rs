//! Keeps the recovery code. The vault protects it, like WPKeep's own SSH key.

use rusqlite::{OptionalExtension, params};
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

use crate::{
    EncryptedCredentials, RecoveryCode,
    credentials::no_site,
    encryption::{Encrypted, decrypt, encrypt},
};

const PLACE: &str = "wpkeep-recovery-code-v1";

/// The code, and whether the user said that they saved it.
pub struct SavedCode {
    pub code: RecoveryCode,
    pub is_saved: bool,
}

struct Row {
    id: Vec<u8>,
    encrypted: Encrypted,
    is_saved: bool,
}

impl EncryptedCredentials {
    /// The recovery code. Makes one the first time.
    pub async fn recovery_code(&self) -> Result<SavedCode> {
        if self.code_row().await?.is_none() {
            self.write_code(&RecoveryCode::random(), false).await?;
        }
        let row = self.code_row().await?.ok_or_else(lost)?;
        let key = match self.vault_key(no_site()?).await {
            Err(error) if error.code == ErrorCode::CredentialUnreadable => return Err(lost()),
            other => other?,
        };
        let secret = decrypt(&key, PLACE, &row.encrypted).map_err(|_| lost())?;
        Ok(SavedCode {
            code: RecoveryCode::from_secret(secret).ok_or_else(lost)?,
            is_saved: row.is_saved,
        })
    }

    pub async fn recovery_code_was_saved(&self) -> Result<()> {
        self.database
            .with(|sql| {
                sql.execute("UPDATE backup_key SET is_saved = 1", [])?;
                Ok(())
            })
            .await
    }

    /// Puts the code back after the password store lost it.
    pub async fn enter_recovery_code(&self, text: &str) -> Result<()> {
        let code = RecoveryCode::parse(text).ok_or_else(not_a_code)?;
        let row = self.code_row().await?;
        if row.is_some_and(|row| row.id != code.id()) {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This is another recovery code than the one that WPKeep used here.",
            ));
        }
        self.write_code(&code, true).await
    }

    /// For a user who lost the code as well. Backups from before can then
    /// never be opened again.
    pub async fn replace_recovery_code(&self) -> Result<()> {
        self.write_code(&RecoveryCode::random(), false).await
    }

    async fn write_code(&self, code: &RecoveryCode, is_saved: bool) -> Result<()> {
        let key = self.key_or_new(no_site()?).await?;
        let encrypted = encrypt(&key, PLACE, code.secret()).map_err(|_| lost())?;
        let id = code.id();
        self.database
            .with(move |sql| {
                sql.execute(
                    "INSERT OR REPLACE INTO backup_key (id, code_id, nonce, value, is_saved)
                     VALUES (1, ?1, ?2, ?3, ?4)",
                    params![id, encrypted.nonce, encrypted.value, is_saved],
                )?;
                Ok(())
            })
            .await
    }

    async fn code_row(&self) -> Result<Option<Row>> {
        self.database
            .with(|sql| {
                let row = sql.query_row(
                    "SELECT code_id, nonce, value, is_saved FROM backup_key",
                    [],
                    |row| {
                        Ok(Row {
                            id: row.get(0)?,
                            encrypted: Encrypted {
                                nonce: row.get(1)?,
                                value: row.get(2)?,
                            },
                            is_saved: row.get(3)?,
                        })
                    },
                );
                Ok(row.optional()?)
            })
            .await
    }
}

pub fn not_a_code() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "This isn't a recovery code. It has seven groups of four letters and digits.",
    )
}

fn lost() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::CredentialUnreadable,
        "This computer's password store no longer has the key for your backups. Enter your recovery code.",
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wpkeep_core::contracts::CredentialVault;
    use wpkeep_testkit::FakeVault;

    use super::*;
    use crate::Database;

    #[tokio::test]
    async fn the_code_stays_and_can_be_entered_again() {
        let database = Database::in_memory().unwrap();
        let vault = Arc::new(FakeVault::default());
        let keys = EncryptedCredentials::new(database.clone(), vault.clone());
        let first = keys.recovery_code().await.unwrap();
        assert!(!first.is_saved);
        keys.recovery_code_was_saved().await.unwrap();
        let again = keys.recovery_code().await.unwrap();
        assert!(again.is_saved);
        let text = first.code.text();
        assert_eq!(again.code.text(), text);

        // As after moving the data to another computer.
        vault.delete(no_site().unwrap()).await.unwrap();
        let error = keys.recovery_code().await.err().unwrap();
        assert_eq!(error.code, ErrorCode::CredentialUnreadable);
        let other = RecoveryCode::random().text();
        for wrong in ["1234", &other] {
            assert!(keys.enter_recovery_code(wrong).await.is_err());
        }
        keys.enter_recovery_code(&text).await.unwrap();
        let back = keys.recovery_code().await.unwrap();
        assert!(back.is_saved);
        assert_eq!(back.code.text(), text);

        keys.replace_recovery_code().await.unwrap();
        let new = keys.recovery_code().await.unwrap();
        assert!(!new.is_saved);
        assert_ne!(new.code.text(), text);
    }
}
