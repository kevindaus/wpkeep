//! A copy of the database from just before an update, because a newer version
//! may change the database in a way that an older one can't read.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags};
use wpkeep_core::contracts::Result;

use crate::database::{file_failed, keep_private, storage_failed};

/// A deleted credential stays in the copy, still encrypted, so the copy is
/// not kept for longer than it is likely to be needed.
const KEEP_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Where the copy of `database` is kept.
#[must_use]
pub fn backup_file(database: &Path) -> PathBuf {
    with_ending(database, ".before-update")
}

/// Copies the database, replacing the previous copy only once this one is
/// complete.
pub fn back_up(database: &Path) -> Result<()> {
    let unfinished = with_ending(database, ".unfinished");
    // SQLite accepts an existing file only when it is empty. Creating it here
    // makes it private before anything is written.
    fs::File::create(&unfinished).map_err(file_failed)?;
    keep_private(&unfinished)?;
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(storage_failed)?;
    connection
        .execute("VACUUM INTO ?1", [unfinished.to_string_lossy()])
        .map_err(storage_failed)?;
    fs::rename(&unfinished, backup_file(database)).map_err(file_failed)
}

/// Removes the copy once it is two weeks old.
pub fn remove_old_backup(database: &Path) {
    let file = backup_file(database);
    let old = fs::metadata(&file)
        .and_then(|details| details.modified())
        .is_ok_and(|made| made.elapsed().is_ok_and(|age| age > KEEP_FOR));
    if old && let Err(error) = fs::remove_file(&file) {
        tracing::warn!(kind = ?error.kind(), "could not remove an old backup");
    }
}

fn with_ending(database: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(database);
    name.push(ending);
    name.into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::Database;

    #[test]
    fn a_backup_can_be_opened_and_replaces_the_one_before() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wpkeep.db");
        // Open, as it is while the app runs.
        let _database = Database::open(&path).unwrap();
        for step in ["one", "two"] {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(&format!("CREATE TABLE {step} (id)"))
                .unwrap();
            back_up(&path).unwrap();
            let copy = Connection::open(backup_file(&path)).unwrap();
            copy.execute_batch(&format!("SELECT id FROM {step}"))
                .unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(backup_file(&path))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(!with_ending(&path, ".unfinished").exists());
    }

    #[test]
    fn a_failed_backup_keeps_the_one_before() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wpkeep.db");
        fs::write(backup_file(&path), "earlier").unwrap();
        assert!(back_up(&path).is_err());
        assert_eq!(fs::read(backup_file(&path)).unwrap(), b"earlier");
    }

    #[test]
    fn a_backup_is_removed_after_two_weeks() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wpkeep.db");
        let copy = fs::File::create(backup_file(&path)).unwrap();
        remove_old_backup(&path);
        assert!(backup_file(&path).exists());
        copy.set_modified(SystemTime::now() - KEEP_FOR - Duration::from_secs(60))
            .unwrap();
        remove_old_backup(&path);
        assert!(!backup_file(&path).exists());
    }
}
