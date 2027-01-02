//! Checks the health of sites, and remembers what was found. ADR 36 has the
//! rules, and [`wpkeep_core::health`] judges.

use std::{collections::HashMap, sync::Arc};

use reqwest::Url;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{ConnectionExt, ErrorCode, ExecuteOptions, Operation, Result, SiteId, WpKeepError},
    health::{Check, Known, Outside, examine},
    operations::{
        CronStatus, CronStatusOutput, Dispatcher, NoInput, SiteHealth, SiteHealthOutput,
        SystemInfo, SystemInfoOutput,
    },
};
use wpkeep_infra::{Database, SavedAnswer};

use crate::{
    outside::Visitor,
    uptime::page::is_same_site,
    views::{FindingView, HealthView},
};

pub struct Health {
    connections: Arc<ConnectionManager>,
    dispatcher: Arc<Dispatcher>,
    database: Database,
    visitor: Visitor,
    changes: broadcast::Sender<()>,
}

/// Everything that one check found. It is saved as the answer to
/// `site.health`, which is a part of it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Found {
    settings: Option<SiteHealthOutput>,
    tasks: Option<Tasks>,
    outside: Option<Outside>,
    /// Why the settings or tasks couldn't be read, though a connection
    /// offers it.
    problem: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Tasks {
    status: CronStatusOutput,
    #[serde(with = "time::serde::rfc3339")]
    read_at: OffsetDateTime,
}

impl Tasks {
    fn now(status: CronStatusOutput) -> Self {
        Self {
            status,
            read_at: OffsetDateTime::now_utc(),
        }
    }
}

impl Health {
    #[must_use]
    pub fn new(
        connections: Arc<ConnectionManager>,
        dispatcher: Arc<Dispatcher>,
        database: Database,
        visitor: Visitor,
    ) -> Self {
        Self {
            connections,
            dispatcher,
            database,
            visitor,
            changes: broadcast::channel(1).0,
        }
    }

    /// Fires when [`Self::list`] has something new.
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// Checks a site now. What can't be read is part of the result, so this
    /// fails only if nothing was checked.
    pub async fn check(&self, site: SiteId, cancel: &CancellationToken) -> Result<()> {
        let snapshot = self.connections.site(site)?;
        if snapshot.site.paused {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This site is paused. Resume it first.",
            ));
        }
        let mut found = Found::default();
        match self.read::<SiteHealth>(site, cancel).await {
            Ok(settings) => {
                found.settings = Some(settings);
                match self.read::<CronStatus>(site, cancel).await {
                    Ok(status) => found.tasks = Some(Tasks::now(status)),
                    Err(error) => found.problem = reason(error)?,
                }
            }
            Err(error) => found.problem = reason(error)?,
        }
        let settings = found.settings.as_ref();
        let home = address(&snapshot.site.url, settings);
        let wordpress = settings.and_then(|settings| settings.address.as_deref());
        let log = settings.and_then(|settings| settings.error_log);
        found.outside = tokio::select! {
            outside = self.visitor.look(&home, wordpress, log) => outside,
            () = cancel.cancelled() => return Err(stopped()),
        };
        self.save(site, &found, OffsetDateTime::now_utc()).await
    }

    async fn read<O: Operation<Input = NoInput>>(
        &self,
        site: SiteId,
        cancel: &CancellationToken,
    ) -> Result<O::Output> {
        let options = ExecuteOptions {
            cancel: cancel.clone(),
            ..ExecuteOptions::default()
        };
        let connection = self.dispatcher.connection(site)?;
        connection.execute::<O>(NoInput {}, options).await.result
    }

    async fn save(&self, site: SiteId, found: &Found, read_at: OffsetDateTime) -> Result<()> {
        let answer = serde_json::to_value(found).map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "WPKeep couldn't save what it found.",
            )
        })?;
        self.database
            .save_answer(SavedAnswer {
                site,
                operation: SiteHealth::ID,
                answer,
                read_at,
            })
            .await?;
        let _ = self.changes.send(());
        Ok(())
    }

    /// The tasks were read for another reason, such as after running them.
    pub async fn learn(&self, site: SiteId, status: CronStatusOutput) -> Result<()> {
        for saved in self.database.saved_answers().await? {
            if saved.site == site
                && saved.operation == SiteHealth::ID
                && let Ok(mut found) = serde_json::from_value::<Found>(saved.answer)
            {
                found.tasks = Some(Tasks::now(status));
                return self.save(site, &found, saved.read_at).await;
            }
        }
        Ok(())
    }

    /// Hides a finding of this site, or shows it again.
    pub async fn ignore(&self, site: SiteId, check: Check, ignored: bool) -> Result<()> {
        self.database.ignore_check(site, check, ignored).await?;
        let _ = self.changes.send(());
        Ok(())
    }

    /// Every site that was checked, judged as of now.
    pub async fn list(&self) -> Result<Vec<HealthView>> {
        let ignored = self.database.ignored_checks().await?;
        let mut infos = HashMap::<SiteId, SystemInfoOutput>::new();
        let mut all = Vec::new();
        for saved in self.database.saved_answers().await? {
            // An answer that this version can't read counts as not read.
            if saved.operation == SystemInfo::ID {
                if let Ok(info) = serde_json::from_value(saved.answer) {
                    infos.insert(saved.site, info);
                }
            } else if saved.operation == SiteHealth::ID
                && let Ok(found) = serde_json::from_value::<Found>(saved.answer)
            {
                all.push((saved.site, found, saved.read_at));
            }
        }
        let now = OffsetDateTime::now_utc();
        let views = all.into_iter().filter_map(|(site, found, checked_at)| {
            let known = Known {
                environment: self.connections.site(site).ok()?.site.environment,
                info: infos.get(&site),
                settings: found.settings.as_ref(),
                tasks: found
                    .tasks
                    .as_ref()
                    .map(|tasks| (&tasks.status, tasks.read_at)),
                outside: found.outside.as_ref(),
            };
            let report = examine(known, now);
            let findings = report.findings.into_iter().map(|finding| FindingView {
                level: finding.level(),
                ignored: ignored.contains(&(site, finding.check())),
                finding,
            });
            Some(HealthView {
                site,
                findings: findings.collect(),
                unknown: report.unknown,
                has_settings: found.settings.is_some(),
                has_outside: found.outside.is_some(),
                problem: found.problem,
                checked_at,
            })
        });
        Ok(views.collect())
    }
}

/// Nothing if no connection of the site can do this. That is no fault.
fn reason(error: WpKeepError) -> Result<Option<String>> {
    match error.code {
        ErrorCode::Cancelled => Err(error),
        ErrorCode::NoAdapter | ErrorCode::Unsupported | ErrorCode::NotGranted => Ok(None),
        _ => Ok(Some(error.message)),
    }
}

fn stopped() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::Cancelled, "The check was stopped.")
}

/// The address that the user entered. Many entered it before the site moved
/// to HTTPS.
fn address(entered: &str, settings: Option<&SiteHealthOutput>) -> String {
    let moved = || {
        let mut address = Url::parse(entered).ok()?;
        let home = Url::parse(settings?.home.as_deref()?).ok()?;
        let is_moved = address.scheme() == "http"
            && address.port().is_none()
            && home.scheme() == "https"
            && is_same_site(&address, &home);
        is_moved.then(|| address.set_scheme("https").ok())??;
        Some(address.into())
    };
    moved().unwrap_or_else(|| entered.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_that_moved_to_https_is_visited_there() {
        let settings = |home: &str| SiteHealthOutput {
            errors_shown: None,
            error_log: None,
            registration: None,
            home: Some(home.to_owned()),
            address: None,
            hidden_from_search: None,
        };
        for (entered, home, expected) in [
            ("http://a.test/", "https://www.a.test", "https://a.test/"),
            ("http://a.test", "http://a.test", "http://a.test"),
            ("http://a.test", "https://b.test", "http://a.test"),
            ("http://a.test:81", "https://a.test", "http://a.test:81"),
            ("https://a.test", "http://a.test", "https://a.test"),
        ] {
            assert_eq!(address(entered, Some(&settings(home))), expected);
        }
        assert_eq!(address("http://a.test", None), "http://a.test");
    }
}
