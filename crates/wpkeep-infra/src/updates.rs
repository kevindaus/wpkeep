//! What WPKeep updates by itself, on which sites, and how that went.

use std::collections::HashMap;

use rusqlite::{Row, params};
use serde_json::Value;
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{Result, RunId, SiteId},
    operations::UpdateSettings,
};

use crate::{
    Database,
    database::StorageError,
    values::{from_json, from_time, from_word, json, optional, time},
};

/// For each site. Those that found nothing to update don't count.
const MOST_RUNS: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedUpdateSettings {
    pub settings: UpdateSettings,
    /// When the user chose the schedule.
    pub scheduled_at: OffsetDateTime,
}

impl Default for SavedUpdateSettings {
    fn default() -> Self {
        Self {
            settings: UpdateSettings::default(),
            scheduled_at: OffsetDateTime::UNIX_EPOCH,
        }
    }
}

/// A site that the user wants to have updated by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatedSite {
    pub added_at: OffsetDateTime,
    pub stopped: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateRunRecord {
    pub id: RunId,
    pub site: SiteId,
    pub by_schedule: bool,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
    /// It changed nothing, so the schedule may try again.
    pub has_failed: bool,
    /// There was nothing to update.
    pub is_empty: bool,
    /// The app's own description.
    pub run: Value,
}

const COLUMNS: &str = "id, site_id, by_schedule, started_at, ended_at, has_failed, is_empty, run";

fn record(row: &Row<'_>) -> Result<UpdateRunRecord, StorageError> {
    Ok(UpdateRunRecord {
        id: from_word(row.get(0)?)?,
        site: from_word(row.get(1)?)?,
        by_schedule: row.get(2)?,
        started_at: from_time(row.get(3)?)?,
        ended_at: optional(row.get(4)?, from_time)?,
        has_failed: row.get(5)?,
        is_empty: row.get(6)?,
        run: from_json(row.get(7)?)?,
    })
}

impl Database {
    /// All that were ever saved. `None` is for the sites without their own.
    pub async fn update_settings(&self) -> Result<HashMap<Option<SiteId>, SavedUpdateSettings>> {
        self.with(|sql| {
            let mut statement =
                sql.prepare("SELECT site_id, settings, scheduled_at FROM update_settings")?;
            let mut rows = statement.query([])?;
            let mut all = HashMap::new();
            while let Some(row) = rows.next()? {
                let saved = SavedUpdateSettings {
                    settings: from_json(row.get(1)?)?,
                    scheduled_at: from_time(row.get(2)?)?,
                };
                all.insert(optional(row.get(0)?, from_word)?, saved);
            }
            Ok(all)
        })
        .await
    }

    /// Saves the settings together with the sites that they start or stop
    /// covering. Nothing in place of settings makes a site use those for all.
    pub async fn save_update_settings(
        &self,
        site: Option<SiteId>,
        saved: Option<SavedUpdateSettings>,
        covered: Vec<SiteId>,
        not_covered: Vec<SiteId>,
        now: OffsetDateTime,
    ) -> Result<()> {
        self.with(move |sql| {
            let site = site.map(|site| site.to_string());
            // `UNIQUE` lets several rows have no site.
            sql.execute("DELETE FROM update_settings WHERE site_id IS ?1", [&site])?;
            if let Some(saved) = saved {
                sql.execute(
                    "INSERT INTO update_settings (site_id, settings, scheduled_at)
                     VALUES (?1, ?2, ?3)",
                    params![site, json(&saved.settings)?, time(saved.scheduled_at)?],
                )?;
            }
            for site in covered {
                // One that is there keeps its time, and why it was stopped.
                sql.execute(
                    "INSERT OR IGNORE INTO updated_sites (site_id, added_at)
                     SELECT id, ?2 FROM sites WHERE id = ?1",
                    params![site.to_string(), time(now)?],
                )?;
            }
            for site in not_covered {
                sql.execute(
                    "DELETE FROM updated_sites WHERE site_id = ?1",
                    [site.to_string()],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn updated_sites(&self) -> Result<HashMap<SiteId, UpdatedSite>> {
        self.with(|sql| {
            let mut statement =
                sql.prepare("SELECT site_id, added_at, stopped FROM updated_sites")?;
            let mut rows = statement.query([])?;
            let mut all = HashMap::new();
            while let Some(row) = rows.next()? {
                let one = UpdatedSite {
                    added_at: from_time(row.get(1)?)?,
                    stopped: row.get(2)?,
                };
                all.insert(from_word(row.get(0)?)?, one);
            }
            Ok(all)
        })
        .await
    }

    /// Does nothing for a site that isn't updated by itself.
    pub async fn stop_updates(&self, site: SiteId, why: String) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "UPDATE updated_sites SET stopped = ?2 WHERE site_id = ?1",
                params![site.to_string(), why],
            )?;
            Ok(())
        })
        .await
    }

    /// From its next planned time on, and not for one that passed meanwhile.
    pub async fn continue_updates(&self, site: SiteId, now: OffsetDateTime) -> Result<()> {
        self.with(move |sql| {
            sql.execute(
                "UPDATE updated_sites SET stopped = NULL, added_at = ?2
                 WHERE site_id = ?1 AND stopped IS NOT NULL",
                params![site.to_string(), time(now)?],
            )?;
            Ok(())
        })
        .await
    }

    /// Adds a run or changes it. Does nothing when the site was removed in the
    /// meantime.
    pub async fn save_update_run(&self, run: UpdateRunRecord) -> Result<()> {
        self.with(move |sql| {
            let site = run.site.to_string();
            sql.execute(
                &format!(
                    "INSERT OR REPLACE INTO update_runs ({COLUMNS})
                     SELECT ?1, id, ?3, ?4, ?5, ?6, ?7, ?8 FROM sites WHERE id = ?2"
                ),
                params![
                    run.id.to_string(),
                    site,
                    run.by_schedule,
                    time(run.started_at)?,
                    run.ended_at.map(time).transpose()?,
                    run.has_failed,
                    run.is_empty,
                    json(&run.run)?,
                ],
            )?;
            if run.ended_at.is_some() {
                // A daily look that finds nothing would push the others out.
                sql.execute(
                    "DELETE FROM update_runs
                     WHERE site_id = ?1 AND is_empty AND ended_at IS NOT NULL AND id <> ?2
                       AND ?3",
                    params![site, run.id.to_string(), run.is_empty],
                )?;
                sql.execute(
                    "DELETE FROM update_runs WHERE site_id = ?1 AND NOT is_empty AND id NOT IN (
                         SELECT id FROM update_runs WHERE site_id = ?1 AND NOT is_empty
                         ORDER BY started_at DESC LIMIT ?2
                     )",
                    params![site, MOST_RUNS],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// The newest first.
    pub async fn update_runs(&self, site: SiteId) -> Result<Vec<UpdateRunRecord>> {
        self.runs_where("site_id = ?1", site.to_string()).await
    }

    pub async fn unfinished_update_runs(&self) -> Result<Vec<UpdateRunRecord>> {
        self.runs_where("ended_at IS NULL AND ?1 = ''", String::new())
            .await
    }

    /// What the schedule started since then.
    pub async fn planned_update_runs(&self, since: OffsetDateTime) -> Result<Vec<UpdateRunRecord>> {
        let since = time(since).map_err(StorageError::report)?;
        self.runs_where("by_schedule AND started_at >= ?1", since)
            .await
    }

    async fn runs_where(
        &self,
        condition: &'static str,
        value: String,
    ) -> Result<Vec<UpdateRunRecord>> {
        self.with(move |sql| {
            let mut statement = sql.prepare(&format!(
                "SELECT {COLUMNS} FROM update_runs WHERE {condition} ORDER BY started_at DESC"
            ))?;
            let mut rows = statement.query([value])?;
            let mut runs = Vec::new();
            while let Some(row) = rows.next()? {
                runs.push(record(row)?);
            }
            Ok(runs)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::Duration;
    use wpkeep_core::{
        contracts::{Environment, Site, SitePolicy, SiteStore},
        operations::BackupSchedule,
    };

    use super::*;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn example_site() -> Site {
        Site {
            id: SiteId::random(),
            name: "Bakery".to_owned(),
            url: "https://example.com".to_owned(),
            environment: Environment::Production,
            linked_site: None,
            category: None,
            tags: Vec::new(),
            identity: None,
            adapter_order: Vec::new(),
            policy: SitePolicy::default_for(Environment::Production),
            paused: false,
        }
    }

    async fn with_sites() -> (Database, [SiteId; 2]) {
        let database = Database::in_memory().unwrap();
        let sites = [example_site(), example_site()];
        for site in &sites {
            database.save_site(site).await.unwrap();
        }
        (database, sites.map(|site| site.id))
    }

    #[tokio::test]
    async fn a_site_stays_covered_with_its_own_time_until_it_is_taken_out() {
        let (database, [a, b]) = with_sites().await;
        let saved = SavedUpdateSettings {
            settings: UpdateSettings {
                schedule: BackupSchedule::Week { day: 6, at: 90 },
                ..UpdateSettings::default()
            },
            scheduled_at: NOW,
        };
        let save = async |site, covered, not_covered, now| {
            let saved = Some(saved.clone());
            let result = database.save_update_settings(site, saved, covered, not_covered, now);
            result.await.unwrap();
        };
        save(None, vec![a, SiteId::random()], vec![b], NOW).await;
        save(None, vec![a, b], vec![], NOW + Duration::DAY).await;
        let all = database.update_settings().await.unwrap();
        assert_eq!(all, HashMap::from([(None, saved.clone())]));
        let sites = database.updated_sites().await.unwrap();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[&a].added_at, NOW);
        assert_eq!(sites[&b].added_at, NOW + Duration::DAY);

        // Saving again doesn't hide that a site needs a look.
        let why = async || database.updated_sites().await.unwrap()[&a].stopped.clone();
        database
            .stop_updates(a, "It broke.".to_owned())
            .await
            .unwrap();
        save(None, vec![a, b], vec![], NOW).await;
        assert_eq!(why().await.as_deref(), Some("It broke."));
        let later = NOW + Duration::WEEK;
        database.continue_updates(a, later).await.unwrap();
        database.continue_updates(b, later).await.unwrap();
        assert_eq!(why().await, None);
        let sites = database.updated_sites().await.unwrap();
        assert_eq!(sites[&a].added_at, later);
        assert_eq!(sites[&b].added_at, NOW + Duration::DAY);

        save(Some(a), vec![], vec![a], NOW).await;
        database.stop_updates(a, "x".to_owned()).await.unwrap();
        database.delete_site(b).await.unwrap();
        assert!(database.updated_sites().await.unwrap().is_empty());
        assert_eq!(database.update_settings().await.unwrap().len(), 2);
        let shared = database.save_update_settings(Some(a), None, vec![a], vec![], NOW);
        shared.await.unwrap();
        assert_eq!(database.update_settings().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn looks_that_find_nothing_leave_room_for_the_others() {
        let (database, [a, b]) = with_sites().await;
        let run = |day: i64, is_empty| UpdateRunRecord {
            id: RunId::random(),
            site: a,
            by_schedule: true,
            started_at: NOW + Duration::days(day),
            ended_at: Some(NOW + Duration::days(day)),
            has_failed: false,
            is_empty,
            run: json!({ "day": day }),
        };
        let mut first = run(0, false);
        first.ended_at = None;
        database.save_update_run(first.clone()).await.unwrap();
        let unfinished = database.unfinished_update_runs().await.unwrap();
        assert_eq!(unfinished, [first.clone()]);
        first.ended_at = Some(NOW);
        first.has_failed = true;
        database.save_update_run(first.clone()).await.unwrap();
        assert!(database.unfinished_update_runs().await.unwrap().is_empty());

        for day in 1..4 {
            database.save_update_run(run(day, true)).await.unwrap();
        }
        let last = run(4, false);
        database.save_update_run(last.clone()).await.unwrap();
        let runs = database.update_runs(a).await.unwrap();
        let days: Vec<_> = runs
            .iter()
            .map(|run| run.run["day"].as_i64().unwrap())
            .collect();
        assert_eq!(days, [4, 3, 0]);
        assert_eq!(runs[2], first);
        let planned = database.planned_update_runs(last.started_at).await.unwrap();
        assert_eq!(planned, [last]);

        for day in 5..110 {
            database.save_update_run(run(day, false)).await.unwrap();
        }
        assert_eq!(database.update_runs(a).await.unwrap().len(), 101);

        // A site that is gone gets no history.
        database.delete_site(b).await.unwrap();
        let orphan = UpdateRunRecord {
            site: b,
            ..run(1, false)
        };
        database.save_update_run(orphan).await.unwrap();
        assert!(database.update_runs(b).await.unwrap().is_empty());
    }
}
