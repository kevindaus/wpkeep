//! How often the user wants sites to run their overdue tasks.

use std::collections::HashMap;

use rusqlite::params;
use wpkeep_core::{
    contracts::{Result, SiteId},
    operations::CronSettings,
};

use crate::{
    Database,
    values::{from_json, from_word, json, optional},
};

impl Database {
    /// All that were ever saved. `None` is for the sites without their own.
    pub async fn cron_settings(&self) -> Result<HashMap<Option<SiteId>, CronSettings>> {
        self.with(|sql| {
            let mut statement = sql.prepare("SELECT site_id, settings FROM cron_settings")?;
            let mut rows = statement.query([])?;
            let mut all = HashMap::new();
            while let Some(row) = rows.next()? {
                all.insert(optional(row.get(0)?, from_word)?, from_json(row.get(1)?)?);
            }
            Ok(all)
        })
        .await
    }

    /// Without settings, the site uses those for all sites.
    pub async fn save_cron_settings(
        &self,
        site: Option<SiteId>,
        settings: Option<CronSettings>,
    ) -> Result<()> {
        self.with(move |sql| {
            let site = site.map(|site| site.to_string());
            // `UNIQUE` lets several rows have no site.
            sql.execute("DELETE FROM cron_settings WHERE site_id IS ?1", [&site])?;
            if let Some(settings) = settings {
                sql.execute(
                    "INSERT INTO cron_settings (site_id, settings) VALUES (?1, ?2)",
                    params![site, json(&settings)?],
                )?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn there_is_one_row_for_all_sites() {
        let database = Database::in_memory().unwrap();
        assert!(database.cron_settings().await.unwrap().is_empty());
        for every in [Some(5), None, Some(60)] {
            let settings = CronSettings { every };
            let saved = database.save_cron_settings(None, Some(settings)).await;
            saved.unwrap();
            assert_eq!(
                database.cron_settings().await.unwrap(),
                HashMap::from([(None, settings)])
            );
        }
        database.save_cron_settings(None, None).await.unwrap();
        assert!(database.cron_settings().await.unwrap().is_empty());
    }
}
