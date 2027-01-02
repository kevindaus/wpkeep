//! Checks from time to time whether visitors can open each website. ADR 22
//! has the rules.

pub(crate) mod page;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use reqwest::Client;
use time::OffsetDateTime;
use tokio::sync::{Semaphore, broadcast};
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{ErrorCode, Result, SiteId, WpKeepError},
};

use crate::views::{UptimeState, UptimeView};
use page::Seen;

/// Many sites can share one server.
const AT_ONCE: usize = 4;
const LOOK_FOR_DUE_EVERY: Duration = Duration::from_secs(15);

/// How often to ask, and whom.
#[derive(Clone, Debug)]
pub struct Pace {
    pub every: Duration,
    /// Before a site counts as down. An update of WordPress or a restart of
    /// the server is often over by then.
    pub again_after: Duration,
    /// Before looking at a site whose code changed. PHP uses the old code for
    /// about two seconds more.
    pub after_change: Duration,
    /// Longer than most visitors wait.
    pub longest_answer: Duration,
    /// Answers whenever this computer is online. WPKeep already asks here for
    /// its own updates.
    pub always_up: String,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(5 * 60),
            again_after: Duration::from_secs(20),
            after_change: Duration::from_secs(3),
            longest_answer: Duration::from_secs(20),
            always_up: "https://github.com".to_owned(),
        }
    }
}

pub struct Uptime {
    connections: Arc<ConnectionManager>,
    client: Option<Client>,
    pace: Pace,
    turns: Semaphore,
    found: Mutex<HashMap<SiteId, Found>>,
    /// Sites that are being checked.
    busy: Mutex<HashSet<SiteId>>,
    changes: broadcast::Sender<()>,
}

struct Found {
    /// A site that moved has to be checked again.
    address: String,
    view: UptimeView,
}

impl Uptime {
    #[must_use]
    pub fn new(connections: Arc<ConnectionManager>, pace: Pace) -> Self {
        Self {
            connections,
            client: page::client("checks whether this site is up", pace.longest_answer),
            pace,
            turns: Semaphore::new(AT_ONCE),
            found: Mutex::default(),
            busy: Mutex::default(),
            changes: broadcast::channel(1).0,
        }
    }

    /// Fires after each check.
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// What is known now. A site that is paused or wasn't checked yet is
    /// left out.
    #[must_use]
    pub fn list(&self) -> Vec<UptimeView> {
        let found = self.found();
        self.addresses()
            .into_iter()
            .filter_map(|(site, address)| {
                let known = found.get(&site).filter(|known| known.address == address)?;
                Some(known.view.clone())
            })
            .collect()
    }

    /// Runs until the app closes.
    pub async fn keep_checking(self: Arc<Self>) {
        let mut sites_changed = self.connections.changes();
        loop {
            self.clone().start_due();
            tokio::select! {
                () = tokio::time::sleep(LOOK_FOR_DUE_EVERY) => {}
                // A new site shouldn't have to wait.
                _ = sites_changed.recv() => {}
            }
        }
    }

    /// Checks one site at once, and believes the first answer.
    pub async fn check_now(&self, site: SiteId) -> Result<()> {
        self.check_page(site, |address| address.to_owned()).await
    }

    /// Checks a site after its code changed. Answers what it found, or nothing
    /// if the site is paused.
    pub async fn check_change(&self, site: SiteId) -> Result<Option<UptimeView>> {
        tokio::time::sleep(self.pace.after_change).await;
        self.check_page(site, page::past_caches).await?;
        Ok(self.list().into_iter().find(|view| view.site == site))
    }

    /// Like [`Self::check_change`], but asks again before it calls a site down.
    pub async fn check_twice(&self, site: SiteId) -> Result<Option<UptimeView>> {
        let first = self.check_change(site).await?;
        if !first
            .as_ref()
            .is_some_and(|page| page.state == UptimeState::Down)
        {
            return Ok(first);
        }
        tokio::time::sleep(self.pace.again_after).await;
        self.check_change(site).await
    }

    async fn check_page(&self, site: SiteId, page: impl FnOnce(&str) -> String) -> Result<()> {
        let snapshot = self.connections.site(site)?;
        let client = self.client.as_ref().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::Unsupported,
                "WPKeep can't check websites on this computer.",
            )
        })?;
        let seen = page::look(client, &page(&snapshot.site.url)).await;
        self.save(client, site, snapshot.site.url, seen).await;
        Ok(())
    }

    fn start_due(self: Arc<Self>) {
        if self.client.is_none() {
            return;
        }
        let now = OffsetDateTime::now_utc();
        let addresses = self.addresses();
        let mut found = self.found();
        found.retain(|site, _| addresses.iter().any(|(other, _)| other == site));
        for (site, address) in addresses {
            // The clock of the computer can also be set back.
            let is_fresh = found.get(&site).is_some_and(|known| {
                known.address == address
                    && (now - known.view.checked_at).unsigned_abs() < self.pace.every
            });
            if is_fresh || !self.busy().insert(site) {
                continue;
            }
            let this = self.clone();
            tokio::spawn(async move {
                this.check(site, address).await;
                this.busy().remove(&site);
            });
        }
    }

    async fn check(&self, site: SiteId, address: String) {
        let Some(client) = &self.client else { return };
        let mut seen = self.look(client, &address).await;
        let was_down = self
            .found()
            .get(&site)
            .is_some_and(|known| known.address == address && known.view.state == UptimeState::Down);
        if !was_down && matches!(seen, Seen::Broken(_) | Seen::Nothing(_)) {
            tokio::time::sleep(self.pace.again_after).await;
            seen = self.look(client, &address).await;
        }
        self.save(client, site, address, seen).await;
    }

    async fn look(&self, client: &Client, address: &str) -> Seen {
        let _turn = self.turns.acquire().await;
        page::look(client, address).await
    }

    async fn save(&self, client: &Client, site: SiteId, address: String, seen: Seen) {
        let (state, problem) = match seen {
            Seen::Page => (UptimeState::Up, None),
            Seen::Broken(problem) => (UptimeState::Down, Some(problem)),
            Seen::Refused(problem) => (UptimeState::Unclear, Some(problem)),
            Seen::Nothing(problem) if page::answers(client, &self.pace.always_up).await => {
                (UptimeState::Down, Some(problem))
            }
            Seen::Nothing(_) => (
                UptimeState::Unclear,
                Some("This computer seems to be offline.".to_owned()),
            ),
        };
        let now = OffsetDateTime::now_utc();
        {
            let mut found = self.found();
            let since = found
                .get(&site)
                .filter(|known| known.address == address && known.view.state == state)
                .map_or(now, |known| known.view.since);
            let view = UptimeView {
                site,
                state,
                problem,
                since,
                checked_at: now,
            };
            found.insert(site, Found { address, view });
        }
        // Nobody listens in tests.
        let _ = self.changes.send(());
    }

    /// Pausing a site means that WPKeep leaves it alone.
    fn addresses(&self) -> Vec<(SiteId, String)> {
        self.connections
            .sites()
            .into_iter()
            .filter(|snapshot| !snapshot.site.paused)
            .map(|snapshot| (snapshot.site.id, snapshot.site.url))
            .collect()
    }

    fn found(&self) -> MutexGuard<'_, HashMap<SiteId, Found>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn busy(&self) -> MutexGuard<'_, HashSet<SiteId>> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
