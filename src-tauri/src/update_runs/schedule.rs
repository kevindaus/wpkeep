//! Starts the updates that the user wants WPKeep to install by itself. ADR 38
//! has the rules.

use std::{collections::HashMap, sync::Arc};

use jiff::ZonedDateTime;
use time::{Duration, OffsetDateTime};
use wpkeep_core::{
    contracts::{ConnectionExt, ExecuteOptions, Operation, Result, SiteId, Validate, WpKeepError},
    operations::{
        BackupSchedule, NoInput, PluginsList, PluginsUpdate, SystemInfo, ThemesList, UpdateSettings,
    },
};
use wpkeep_infra::SavedUpdateSettings;

use super::{End, MOST_AT_ONCE, UpdateRuns, choose::choose, read};
use crate::{
    backup_schedule::{Attempt, is_due},
    views::{SiteUpdatesView, UpdateItem, UpdateSettingsView},
};

/// Longer than a week and a change of the clocks.
const SCHEDULE_REACHES: Duration = Duration::days(9);

impl UpdateRuns {
    /// Of one site, or of all sites that have none of their own.
    pub async fn settings(&self, site: Option<SiteId>) -> Result<UpdateSettingsView> {
        let mut settings = self.database.update_settings().await?;
        let own = site.and_then(|site| settings.remove(&Some(site)));
        Ok(UpdateSettingsView {
            is_own: own.is_some(),
            settings: own
                .or_else(|| settings.remove(&None))
                .unwrap_or_default()
                .settings,
        })
    }

    /// The settings for all sites, with the sites that the user agreed to. No
    /// other site is updated from then on.
    pub async fn set_shared(&self, settings: UpdateSettings, sites: Vec<SiteId>) -> Result<()> {
        let all = self.connections.sites();
        let (covered, others) = all
            .iter()
            .map(|one| one.site.id)
            .partition(|site| sites.contains(site));
        self.change(None, Some(settings), covered, others).await
    }

    /// Without settings, the site uses those for all.
    pub async fn set_own(
        &self,
        site: SiteId,
        settings: Option<UpdateSettings>,
        is_covered: bool,
    ) -> Result<()> {
        self.connections.site(site)?;
        let (covered, others) = if is_covered {
            (vec![site], Vec::new())
        } else {
            (Vec::new(), vec![site])
        };
        self.change(Some(site), settings, covered, others).await
    }

    async fn change(
        &self,
        site: Option<SiteId>,
        settings: Option<UpdateSettings>,
        covered: Vec<SiteId>,
        others: Vec<SiteId>,
    ) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        let saved = match settings {
            None => None,
            Some(settings) => {
                settings.validate().map_err(|problem| {
                    WpKeepError::harmless(
                        wpkeep_core::contracts::ErrorCode::InvalidInput,
                        format!("WPKeep can't use these settings: {problem}."),
                    )
                })?;
                let mut all = self.database.update_settings().await?;
                let old = all.remove(&site).or_else(|| all.remove(&None));
                let old = old.unwrap_or_default();
                let is_new = old.settings.schedule != settings.schedule;
                Some(SavedUpdateSettings {
                    settings,
                    scheduled_at: if is_new { now } else { old.scheduled_at },
                })
            }
        };
        self.database
            .save_update_settings(site, saved, covered, others, now)
            .await?;
        self.tell_outcome();
        Ok(())
    }

    /// For the list of sites.
    pub async fn overview(&self) -> Result<Vec<SiteUpdatesView>> {
        let settings = self.database.update_settings().await?;
        let mut covered = self.database.updated_sites().await?;
        let can_put_back = self.backups.can_put_back().await?;
        let view = |site: SiteId| {
            let agreed = covered.remove(&site);
            let saved = settings.get(&Some(site)).or_else(|| settings.get(&None));
            SiteUpdatesView {
                site,
                is_covered: agreed.is_some(),
                is_own: settings.contains_key(&Some(site)),
                schedule: saved
                    .filter(|_| agreed.is_some())
                    .map_or(BackupSchedule::Never, |saved| saved.settings.schedule),
                stopped: agreed.and_then(|agreed| agreed.stopped),
                can_put_back: can_put_back.get(&site).copied().unwrap_or_default(),
            }
        };
        let sites = self.connections.sites();
        Ok(sites.iter().map(|one| one.site.id).map(view).collect())
    }

    /// The user has looked at the site.
    pub async fn go_on(&self, site: SiteId) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        self.database.continue_updates(site, now).await?;
        self.tell_outcome();
        Ok(())
    }

    /// Starts the runs whose time has come, a few at a time. The others follow
    /// when one of them ends.
    pub async fn start_due(self: &Arc<Self>, now: &ZonedDateTime) -> Result<()> {
        let covered = self.database.updated_sites().await?;
        let settings = self.database.update_settings().await?;
        if covered.is_empty() || settings.is_empty() {
            return Ok(());
        }
        let since = OffsetDateTime::from_unix_timestamp(now.timestamp().as_second())
            .unwrap_or_else(|_| OffsetDateTime::now_utc())
            - SCHEDULE_REACHES;
        let mut attempts = HashMap::<SiteId, Vec<Attempt>>::new();
        for run in &self.database.planned_update_runs(since).await? {
            attempts.entry(run.site).or_default().push(run.into());
        }
        let mut due = Vec::new();
        for snapshot in self.connections.sites() {
            let site = snapshot.site.id;
            let (Some(agreed), Some(saved)) = (
                covered.get(&site).filter(|agreed| agreed.stopped.is_none()),
                settings.get(&Some(site)).or_else(|| settings.get(&None)),
            ) else {
                continue;
            };
            let can_be_updated = snapshot.profiles.iter().any(|profile| {
                profile.enabled && self.connections.handles(&profile.kind, &PluginsUpdate::ID)
            });
            let chosen_at = saved.scheduled_at.max(agreed.added_at);
            let so_far = attempts.get(&site).map_or(&[][..], Vec::as_slice);
            if !snapshot.site.paused
                && can_be_updated
                && !self.backups.is_busy(site)
                && !self.dispatcher.is_held(site)
                && is_due(saved.settings.schedule, chosen_at, so_far, now)
            {
                due.push((site, saved.settings.clone()));
            }
        }
        if due.is_empty() || !self.backups.may_start_alone().await? {
            return Ok(());
        }
        for (site, settings) in due {
            let server = self.backups.server(site);
            let busy: Vec<_> = self
                .list()
                .into_iter()
                .filter(|run| run.stage.is_active())
                .map(|run| self.backups.server(run.site))
                .collect();
            if busy.len() >= MOST_AT_ONCE {
                break;
            }
            if !busy.contains(&server) && !self.backups.uses_server(&server) {
                self.begin(site, Vec::new(), Some(settings))?;
            }
        }
        Ok(())
    }

    /// Logs in and asks the site what there is to update now.
    pub(super) async fn find(
        &self,
        site: SiteId,
        settings: &UpdateSettings,
    ) -> Result<Vec<UpdateItem>, End> {
        let failed = |error: WpKeepError| End::Failed(error.message);
        let connection = self.dispatcher.connection(site).map_err(failed)?;
        let options = ExecuteOptions::default;
        let info = connection.execute::<SystemInfo>(NoInput {}, options());
        let info = info.await.result.map_err(failed)?;
        if info.multisite {
            return Err(End::Failed(
                "This is a network of several sites, which WPKeep doesn't update by itself."
                    .to_owned(),
            ));
        }
        let plugins = connection.execute::<PluginsList>(NoInput {}, options());
        let plugins = plugins.await.result.map_err(failed)?.plugins;
        let themes = connection.execute::<ThemesList>(NoInput {}, options());
        let themes = themes.await.result.map_err(failed)?.themes;
        let past = self.database.update_runs(site).await.map_err(failed)?;
        let past: Vec<_> = past.into_iter().filter_map(read).collect();
        Ok(choose(settings, &info, &plugins, &themes, &past))
    }
}
