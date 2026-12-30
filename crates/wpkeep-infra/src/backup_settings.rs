//! How the user wants sites to be backed up.

use std::{collections::HashMap, path::PathBuf};

use rusqlite::params;
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{Result, SiteId},
    operations::BackupSettings,
};

use crate::{
    Database,
    database::StorageError,
    values::{from_json, from_time, from_word, json, optional, time},
};

/// The settings of one site, or of all that have none of their own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBackupSettings {
    pub settings: BackupSettings,
    /// Chosen by the user. Otherwise it is WPKeep's own.
    pub folder: Option<PathBuf>,
    /// When the user chose the schedule.
    pub scheduled_at: OffsetDateTime,
}

impl Default for SavedBackupSettings {
    fn default() -> Self {
        Self {
            settings: BackupSettings::default(),
            folder: None,
            scheduled_at: OffsetDateTime::UNIX_EPOCH,
        }
    }
}

impl Database {
    /// All that were ever saved. `None` is for the sites without their own.
    pub async fn backup_settings(&self) -> Result<HashMap<Option<SiteId>, SavedBackupSettings>> {
        self.with(|sql| {
            let mut statement =
                sql.prepare("SELECT site_id, settings, folder, scheduled_at FROM backup_settings")?;
            let mut rows = statement.query([])?;
            let mut all = HashMap::new();
            while let Some(row) = rows.next()? {
                let saved = SavedBackupSettings {
                    settings: from_json(row.get(1)?)?,
                    folder: row.get::<_, Option<String>>(2)?.map(Into::into),
                    scheduled_at: from_time(row.get(3)?)?,
                };
                all.insert(optional(row.get(0)?, from_word)?, saved);
            }
            Ok(all)
        })
        .await
    }

    pub async fn save_backup_settings(
        &self,
        site: Option<SiteId>,
        saved: SavedBackupSettings,
    ) -> Result<()> {
        self.with(move |sql| {
            let site = site.map(|site| site.to_string());
            // `UNIQUE` lets several rows have no site.
            sql.execute("DELETE FROM backup_settings WHERE site_id IS ?1", [&site])?;
            let folder = saved
                .folder
                .as_ref()
                .map(|folder| folder.to_str().ok_or(StorageError::Format))
                .transpose()?;
            sql.execute(
                "INSERT INTO backup_settings (site_id, settings, folder, scheduled_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    site,
                    json(&saved.settings)?,
                    folder,
                    time(saved.scheduled_at)?
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// The site then uses those for all sites.
    pub async fn forget_backup_settings(&self, site: SiteId) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "DELETE FROM backup_settings WHERE site_id = ?1",
                [site.to_string()],
            )?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use wpkeep_core::operations::BackupSchedule;

    use super::*;

    #[tokio::test]
    async fn there_is_one_row_for_all_sites() {
        let database = Database::in_memory().unwrap();
        assert!(database.backup_settings().await.unwrap().is_empty());
        let mut saved = SavedBackupSettings::default();
        database
            .save_backup_settings(None, saved.clone())
            .await
            .unwrap();
        saved.settings.keep = 3;
        saved.settings.schedule = BackupSchedule::Week { day: 6, at: 90 };
        saved.folder = Some("/disk/my backups".into());
        database
            .save_backup_settings(None, saved.clone())
            .await
            .unwrap();
        assert_eq!(
            database.backup_settings().await.unwrap(),
            HashMap::from([(None, saved)])
        );
    }
}
