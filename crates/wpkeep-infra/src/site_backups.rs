//! The history of every site's backups.

use std::path::PathBuf;

use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{BackupId, Result, SiteId},
    operations::BackupScope,
};

use crate::{
    Database,
    database::StorageError,
    values::{from_time, from_word, optional, time, word},
};

const COLUMNS: &str = "id, site_id, site_name, started_by, scope, state, problem, started_at,
    ended_at, file, size, files, content_size, links, changed_files, wordpress_version, plugins,
    is_kept";

/// One attempt to back up a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupRecord {
    pub id: BackupId,
    pub site_id: SiteId,
    /// Kept as text, because the backup outlives the site.
    pub site_name: String,
    pub started_by: StartedBy,
    pub scope: BackupScope,
    pub state: BackupState,
    /// Why it failed, in WPKeep's own words.
    pub problem: Option<String>,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
    pub file: PathBuf,
    /// Of the file on this computer.
    pub size: u64,
    pub contents: BackupContents,
    pub changed_files: u32,
    pub wordpress_version: Option<String>,
    pub plugins: Option<u32>,
    /// WPKeep never deletes it on its own.
    pub is_kept: bool,
}

/// What was found in a backup when it was read again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupContents {
    pub files: u64,
    /// The database and the files, before compression.
    pub bytes: u64,
    /// Saved as links. What they lead to is not in the backup.
    pub links: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    Hand,
    Schedule,
    Update,
    /// Before a restore replaces what is there.
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupState {
    Running,
    /// Every part arrived, and the file was read again and is fine.
    Complete,
    Failed,
    Cancelled,
}

impl Database {
    /// Adds the backup, or replaces the one with the same ID.
    pub async fn save_backup(&self, backup: &BackupRecord) -> Result<()> {
        let backup = backup.clone();
        self.with(move |sql| {
            sql.execute(
                &format!(
                    "INSERT OR REPLACE INTO site_backups ({COLUMNS}) VALUES
                     (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)"
                ),
                params![
                    backup.id.to_string(),
                    backup.site_id.to_string(),
                    backup.site_name,
                    word(&backup.started_by)?,
                    word(&backup.scope)?,
                    word(&backup.state)?,
                    backup.problem,
                    time(backup.started_at)?,
                    backup.ended_at.map(time).transpose()?,
                    backup.file.to_str().ok_or(StorageError::Format)?,
                    number(backup.size)?,
                    number(backup.contents.files)?,
                    number(backup.contents.bytes)?,
                    number(backup.contents.links)?,
                    backup.changed_files,
                    backup.wordpress_version,
                    backup.plugins,
                    backup.is_kept,
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// The newest first.
    pub async fn backups(&self, site: SiteId) -> Result<Vec<BackupRecord>> {
        self.find_backups(
            "site_id = ?1 ORDER BY started_at DESC, rowid DESC",
            site.to_string(),
        )
        .await
    }

    pub async fn backup(&self, id: BackupId) -> Result<Option<BackupRecord>> {
        Ok(self.find_backups("id = ?1", id.to_string()).await?.pop())
    }

    /// Those that were cut off when the app closed, if nothing runs yet.
    pub async fn unfinished_backups(&self) -> Result<Vec<BackupRecord>> {
        self.find_backups("state = ?1", "running".to_owned()).await
    }

    /// Of every site, the oldest first.
    pub async fn all_backups(&self) -> Result<Vec<BackupRecord>> {
        self.find_backups("?1 = '' ORDER BY started_at, rowid", String::new())
            .await
    }

    pub async fn keep_backup(&self, id: BackupId, keep: bool) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "UPDATE site_backups SET is_kept = ?2 WHERE id = ?1",
                params![id.to_string(), keep],
            )?;
            Ok(())
        })
        .await
    }

    /// Forgets the backup. The file is the caller's business.
    pub async fn forget_backup(&self, id: BackupId) -> Result<()> {
        self.with(move |sql| {
            sql.execute("DELETE FROM site_backups WHERE id = ?1", [id.to_string()])?;
            Ok(())
        })
        .await
    }

    async fn find_backups(&self, which: &'static str, value: String) -> Result<Vec<BackupRecord>> {
        self.with(move |sql| {
            let mut statement =
                sql.prepare(&format!("SELECT {COLUMNS} FROM site_backups WHERE {which}"))?;
            let mut rows = statement.query([value])?;
            let mut backups = Vec::new();
            while let Some(row) = rows.next()? {
                backups.push(record(row)?);
            }
            Ok(backups)
        })
        .await
    }
}

fn record(row: &Row<'_>) -> Result<BackupRecord, StorageError> {
    let size = |column| -> Result<u64, StorageError> {
        u64::try_from(row.get::<_, i64>(column)?).map_err(|_| StorageError::Format)
    };
    Ok(BackupRecord {
        id: from_word(row.get(0)?)?,
        site_id: from_word(row.get(1)?)?,
        site_name: row.get(2)?,
        started_by: from_word(row.get(3)?)?,
        scope: from_word(row.get(4)?)?,
        state: from_word(row.get(5)?)?,
        problem: row.get(6)?,
        started_at: from_time(row.get(7)?)?,
        ended_at: optional(row.get(8)?, from_time)?,
        file: row.get::<_, String>(9)?.into(),
        size: size(10)?,
        contents: BackupContents {
            files: size(11)?,
            bytes: size(12)?,
            links: size(13)?,
        },
        changed_files: row.get(14)?,
        wordpress_version: row.get(15)?,
        plugins: row.get(16)?,
        is_kept: row.get(17)?,
    })
}

fn number(value: u64) -> Result<i64, StorageError> {
    i64::try_from(value).map_err(|_| StorageError::Format)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_history_shows_what_was_saved() {
        let database = Database::in_memory().unwrap();
        let site = SiteId::random();
        let mut old = BackupRecord {
            id: BackupId::random(),
            site_id: site,
            site_name: "Bakery".to_owned(),
            started_by: StartedBy::Hand,
            scope: BackupScope::Content,
            state: BackupState::Running,
            problem: None,
            started_at: OffsetDateTime::UNIX_EPOCH,
            ended_at: None,
            file: "/backups/a b".into(),
            size: 0,
            contents: BackupContents::default(),
            changed_files: 0,
            wordpress_version: None,
            plugins: None,
            is_kept: false,
        };
        database.save_backup(&old).await.unwrap();
        assert_eq!(database.unfinished_backups().await.unwrap(), [old.clone()]);
        old.state = BackupState::Failed;
        old.problem = Some("No room.".to_owned());
        old.ended_at = Some(OffsetDateTime::UNIX_EPOCH);
        database.save_backup(&old).await.unwrap();
        assert!(database.unfinished_backups().await.unwrap().is_empty());

        let mut new = BackupRecord {
            id: BackupId::random(),
            state: BackupState::Complete,
            started_at: OffsetDateTime::UNIX_EPOCH + time::Duration::days(1),
            size: 5_000_000_000,
            contents: BackupContents {
                files: 3,
                bytes: 9_000_000_000,
                links: 1,
            },
            changed_files: 2,
            wordpress_version: Some("7.0".to_owned()),
            plugins: Some(4),
            ..old.clone()
        };
        database.save_backup(&new).await.unwrap();
        assert_eq!(
            database.backups(site).await.unwrap(),
            [new.clone(), old.clone()]
        );
        assert_eq!(
            database.all_backups().await.unwrap(),
            [old.clone(), new.clone()]
        );
        assert!(database.backups(SiteId::random()).await.unwrap().is_empty());

        database.keep_backup(new.id, true).await.unwrap();
        new.is_kept = true;
        assert_eq!(database.backup(new.id).await.unwrap(), Some(new));
        database.forget_backup(old.id).await.unwrap();
        assert_eq!(database.backup(old.id).await.unwrap(), None);
    }
}
