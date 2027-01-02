//! Lets Claude use WPKeep, for the sites that the user picked. ADR 38 has the
//! rules. The extension in the folder `claude` is the other half.

mod door;
mod text;
mod tools;

use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};
use uuid::Uuid;
use wpkeep_core::{
    connections::SiteSnapshot,
    contracts::{ErrorCategory, ErrorCode, Operation, SiteId, WpKeepError},
    operations::{PluginsList, SiteCheck, SystemInfo, ThemesList},
};
use wpkeep_infra::ClaudeAccess;

use crate::{
    backend::Backend,
    views::{SoftwareView, UptimeView, VaultView},
};
use tools::{Asked, FindSoftware, GetSite, ListSites, ReadAgain, SiteFacts};

pub use door::address;
pub use tools::definitions;

/// Goes up when an older extension can't work with this version any more.
pub const EXTENSION: u32 = 1;
/// Many sites can share one server, and each of these logs in.
const READ_AT_ONCE: usize = 3;
/// For one site. Claude waits for all of them.
const LONGEST_READ: Duration = Duration::from_secs(90);

/// Why Claude gets no answer. Claude sees this text, so it never repeats what
/// a server or a site said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(pub String);

impl From<&str> for Refusal {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

pub struct Claude {
    backend: Arc<Backend>,
    reading: Semaphore,
    is_on: watch::Sender<bool>,
}

impl Claude {
    pub async fn new(backend: Arc<Backend>) -> Result<Self, WpKeepError> {
        let is_on = backend.claude_access().await?.is_on;
        Ok(Self {
            backend,
            reading: Semaphore::new(READ_AT_ONCE),
            is_on: watch::Sender::new(is_on),
        })
    }

    pub async fn access(&self) -> Result<ClaudeAccess, WpKeepError> {
        self.backend.claude_access().await
    }

    /// Takes effect at once, also for a question that is being answered.
    pub async fn set_access(&self, access: ClaudeAccess) -> Result<(), WpKeepError> {
        let is_on = access.is_on;
        self.backend.save_claude_access(access).await?;
        self.is_on.send_replace(is_on);
        Ok(())
    }

    /// Answers Claude for as long as the app runs. While the connection is
    /// off, nothing can reach WPKeep.
    pub async fn keep_answering(self: Arc<Self>, folder: &Path) {
        door::keep(self, folder).await;
    }

    /// Does what one tool promises.
    pub async fn answer(&self, tool: &str, arguments: Value) -> Result<Value, Refusal> {
        let allowed = self.allowed().await?;
        match self.backend.vault_status().await {
            Ok(VaultView::Ready) => {}
            Ok(_) => return Err("WPKeep is locked. The user has to unlock it first.".into()),
            Err(_) => return Err(own_data()),
        }
        match tool {
            tools::LIST_SITES => {
                let asked: ListSites = read(arguments)?;
                Ok(asked.answer(&self.facts(&allowed).await?))
            }
            tools::FIND_SOFTWARE => {
                let asked: FindSoftware = read(arguments)?;
                Ok(asked.answer(&self.facts(&allowed).await?))
            }
            tools::GET_SITE => {
                let GetSite { site_id } = read(arguments)?;
                let facts = self.facts(&allowed).await?;
                let facts = facts.iter().find(|one| one.id() == site_id);
                self.details(facts.ok_or_else(no_site)?).await
            }
            tools::READ_SITE_AGAIN => self.read_again(read(arguments)?, &allowed).await,
            _ => Err("This version of WPKeep doesn't have this tool.".into()),
        }
    }

    async fn allowed(&self) -> Result<ClaudeAccess, Refusal> {
        let access = self.access().await.map_err(|_| own_data())?;
        if access.is_on {
            Ok(access)
        } else {
            Err("The user switched the connection to Claude off in WPKeep.".into())
        }
    }

    /// What WPKeep knows about the picked sites, without asking them.
    async fn facts(&self, allowed: &ClaudeAccess) -> Result<Vec<SiteFacts>, Refusal> {
        let software = self.backend.software().await.map_err(|_| own_data())?;
        let mut software: HashMap<SiteId, SoftwareView> =
            software.into_iter().map(|one| (one.site, one)).collect();
        let backups = self.backend.backups.overview().await;
        let mut backups: HashMap<SiteId, _> = backups
            .map_err(|_| own_data())?
            .into_iter()
            .filter_map(|one| Some((one.site, one.last_at?)))
            .collect();
        let mut websites: HashMap<SiteId, UptimeView> = self
            .backend
            .uptime
            .list()
            .into_iter()
            .map(|one| (one.site, one))
            .collect();
        let mut facts: Vec<_> = self
            .backend
            .connections
            .sites()
            .into_iter()
            .filter(|one| allowed.allows(one.site.id))
            .map(|SiteSnapshot { site, status, .. }| SiteFacts {
                software: software.remove(&site.id),
                website: websites.remove(&site.id),
                last_backup: backups.remove(&site.id),
                site,
                status,
            })
            .collect();
        facts.sort_by_cached_key(|one| (one.site.name.to_lowercase(), one.id().to_string()));
        Ok(facts)
    }

    async fn details(&self, facts: &SiteFacts) -> Result<Value, Refusal> {
        let backups = self.backend.backups.list(facts.id()).await;
        Ok(facts.details(&backups.map_err(|_| own_data())?))
    }

    async fn read_again(&self, asked: ReadAgain, allowed: &ClaudeAccess) -> Result<Value, Refusal> {
        let sites = asked.sites()?;
        if !sites.iter().all(|site| allowed.allows(*site)) {
            return Err(no_site());
        }
        let results = futures_util::future::join_all(
            sites
                .iter()
                .map(async |site| (*site, self.read_site(*site).await)),
        )
        .await;
        // The user may have changed their mind while the sites answered.
        let allowed = self.allowed().await?;
        let facts = self.facts(&allowed).await?;
        let mut answers = Vec::new();
        for (site, result) in results {
            let Some(known) = facts.iter().find(|one| one.id() == site) else {
                continue;
            };
            let problem = result.err().map(|code| why(code));
            answers.push(json!({
                "was_read": problem.is_none(),
                "why_not": problem,
                "site": self.details(known).await?,
            }));
        }
        Ok(json!({ "note": tools::NOTE, "sites": answers }))
    }

    /// Reads a site and keeps its answers. Ends at the first problem.
    async fn read_site(&self, site: SiteId) -> Result<(), ErrorCode> {
        let _turn = self
            .reading
            .acquire()
            .await
            .map_err(|_| ErrorCode::Cancelled)?;
        // The user may have switched it off while this site waited its turn.
        if !self.allowed().await.is_ok_and(|now| now.allows(site)) {
            return Err(ErrorCode::Cancelled);
        }
        let was_open = !self.backend.connections.open_sessions(site).is_empty();
        let request = format!("claude-{}", Uuid::new_v4());
        let reading = async {
            for operation in [
                SystemInfo::ID,
                PluginsList::ID,
                ThemesList::ID,
                SiteCheck::ID,
            ] {
                self.backend
                    .run(request.clone(), site, operation, json!({}), None)
                    .await
                    .and_then(|outcome| outcome.result)
                    .map_err(|error| error.code)?;
            }
            Ok(())
        };
        tokio::pin!(reading);
        let result = tokio::select! {
            result = &mut reading => result,
            () = tokio::time::sleep(LONGEST_READ) => {
                self.backend.cancel(&request);
                reading.await
            }
        };
        if !was_open {
            self.backend.connections.disconnect(site);
        }
        result
    }
}

fn read<T: DeserializeOwned + Asked>(arguments: Value) -> Result<T, Refusal> {
    let asked = if arguments.is_null() {
        json!({})
    } else {
        arguments
    };
    serde_json::from_value(asked).map_err(|_| Refusal(format!("This tool needs {}.", T::NEEDS)))
}

/// The same for a site that doesn't exist and for one that wasn't picked.
fn no_site() -> Refusal {
    "WPKeep has no such site, or the user didn't share it with Claude.".into()
}

fn own_data() -> Refusal {
    "WPKeep couldn't read its own data on this computer.".into()
}

/// WPKeep's messages can name servers and accounts, so Claude gets only this.
fn why(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::PolicyBlocked => {
            "The site is paused or busy, or its settings in WPKeep don't allow this."
        }
        ErrorCode::Cancelled | ErrorCode::OperationTimedOut => "The site took too long to answer.",
        ErrorCode::UpdateFailed => "WPKeep is about to restart for an update.",
        _ => match code.category() {
            ErrorCategory::Network => "WPKeep couldn't reach the server.",
            ErrorCategory::Trust | ErrorCategory::Authentication | ErrorCategory::Credential => {
                "WPKeep couldn't log in. The user has to look at the site in WPKeep."
            }
            ErrorCategory::Permission | ErrorCategory::Capability => {
                "The site's connection in WPKeep can't do this."
            }
            _ => "The site gave no usable answer. WPKeep shows more about it.",
        },
    }
}
