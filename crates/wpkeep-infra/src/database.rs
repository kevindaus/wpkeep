use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

const MIGRATIONS: &[M<'_>] = &[
    M::up(include_str!("migrations/001_sites_and_credentials.sql")),
    M::up(include_str!("migrations/002_operation_runs.sql")),
    M::up(include_str!("migrations/003_host_keys.sql")),
    M::up(include_str!("migrations/004_own_key.sql")),
    M::up(include_str!("migrations/005_tags_and_categories.sql")),
    M::up(include_str!("migrations/006_saved_answers.sql")),
    M::up(include_str!("migrations/007_site_backups.sql")),
    M::up(include_str!("migrations/008_backup_settings.sql")),
    M::up(include_str!("migrations/009_old_files.sql")),
    M::up(include_str!("migrations/010_cron_settings.sql")),
    M::up(include_str!("migrations/011_automatic_updates.sql")),
    M::up(include_str!("migrations/012_claude_access.sql")),
    M::up(include_str!("migrations/013_claude_asked.sql")),
    M::up(include_str!("migrations/014_claude_changes.sql")),
    M::up(include_str!("migrations/015_ignored_checks.sql")),
];

/// WPKeep's own data file. Clones share one connection.
#[derive(Clone)]
pub struct Database {
    connection: Arc<Mutex<Connection>>,
}

impl Database {
    /// Opens the file, creating it or bringing it up to date when needed.
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path).map_err(storage_failed)?;
        keep_private(path)?;
        Self::prepare(connection)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory().map_err(storage_failed)?)
    }

    fn prepare(mut connection: Connection) -> Result<Self> {
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA secure_delete = ON;
                 PRAGMA busy_timeout = 5000;",
            )
            .map_err(storage_failed)?;
        Migrations::from_slice(MIGRATIONS)
            .to_latest(&mut connection)
            .map_err(|error| {
                tracing::error!(%error, "could not update the database");
                failure()
            })?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Runs `work` in one transaction, away from the async threads. If it
    /// fails, nothing it wrote is kept.
    pub(crate) async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection.lock().unwrap_or_else(PoisonError::into_inner);
            let transaction = connection.transaction().map_err(storage_failed)?;
            let value = work(&transaction).map_err(StorageError::report)?;
            transaction.commit().map_err(storage_failed)?;
            Ok(value)
        })
        .await
        .unwrap_or_else(|_| Err(failure()))
    }
}

/// Hides site names and addresses from other accounts on the computer. SQLite
/// gives its temporary files the same permissions. On Windows, the user's data
/// folder is already private.
pub(crate) fn keep_private(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(file_failed)?;
    }
    let _ = path;
    Ok(())
}

/// Why reading or writing WPKeep's own data failed.
pub(crate) enum StorageError {
    Sqlite(rusqlite::Error),
    /// A stored value is not one this version understands.
    Format,
}

impl StorageError {
    pub(crate) fn report(self) -> WpKeepError {
        match self {
            Self::Sqlite(error) => storage_failed(error),
            Self::Format => {
                tracing::error!("a stored value could not be read");
                failure()
            }
        }
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

/// Logs the code only. The full error can repeat stored values.
pub(crate) fn storage_failed(error: rusqlite::Error) -> WpKeepError {
    tracing::error!(code = ?error.sqlite_error_code(), "database error");
    failure()
}

pub(crate) fn file_failed(error: std::io::Error) -> WpKeepError {
    tracing::error!(kind = ?error.kind(), "could not write a database file");
    failure()
}

fn failure() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep couldn't read or save its own data on this computer.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_valid() {
        Migrations::from_slice(MIGRATIONS).validate().unwrap();
    }

    #[tokio::test]
    async fn sites_from_before_tags_stay() {
        use wpkeep_core::contracts::SiteStore;
        let mut old = Connection::open_in_memory().unwrap();
        Migrations::from_slice(MIGRATIONS)
            .to_version(&mut old, 4)
            .unwrap();
        old.execute(
            "INSERT INTO sites VALUES
             ('6f2c1f0e-7a3b-4c55-9d0e-0a1b2c3d4e5f', 'Bakery', 'https://example.com', 'production',
              NULL, NULL, '[\"ssh\"]',
              '{\"allow_sensitive\":true,\"allow_change\":true,\"allow_destructive\":true,\"confirm_every_change\":true}',
              0)",
            [],
        )
        .unwrap();
        let sites = Database::prepare(old).unwrap().sites().await.unwrap();
        assert_eq!(sites[0].name, "Bakery");
        assert_eq!(sites[0].category, None);
        assert!(sites[0].tags.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn other_accounts_cannot_read_the_files() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let _database = Database::open(&folder.path().join("wpkeep.db")).unwrap();
        for file in std::fs::read_dir(folder.path()).unwrap() {
            let mode = file.unwrap().metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    #[tokio::test]
    async fn a_failed_change_leaves_nothing_behind() {
        let database = Database::in_memory().unwrap();
        let result = database
            .with(|sql| {
                sql.execute("INSERT INTO passphrase_keys VALUES ('a', x'00', x'00')", [])?;
                Err::<(), _>(StorageError::Format)
            })
            .await;
        assert_eq!(result.unwrap_err().code, ErrorCode::StorageFailed);

        let count: i64 = database
            .with(|sql| {
                Ok(sql.query_row("SELECT count(*) FROM passphrase_keys", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
