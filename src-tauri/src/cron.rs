//! Asks websites to run their overdue scheduled tasks. ADR 34 has the rules.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use reqwest::{Client, Response, StatusCode, Url};
use time::OffsetDateTime;
use tokio::sync::{Semaphore, broadcast};
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{
        ConfirmationToken, Effect, Environment, ErrorCode, Result, SiteId, Validate, WpKeepError,
    },
    operations::{
        Agreement, Beside, CronRun, CronRunOutput, CronSettings, CronStatusOutput, Dispatcher,
    },
};
use wpkeep_infra::Database;

use crate::{
    uptime::page,
    views::{CronSettingsView, CronState, CronView},
};

/// WordPress goes on with its tasks after WPKeep stops waiting.
const LONGEST_ANSWER: Duration = Duration::from_secs(30);
/// An answer from WordPress is empty. This is enough to recognize a page.
const MOST_BYTES: usize = 64 * 1024;
/// Many sites can share one server.
const AT_ONCE: usize = 4;

pub struct Cron {
    connections: Arc<ConnectionManager>,
    dispatcher: Arc<Dispatcher>,
    database: Database,
    client: Option<Client>,
    turns: Semaphore,
    /// Sites that wait for an automatic run or have one now.
    busy: Mutex<HashSet<SiteId>>,
    changes: broadcast::Sender<()>,
    found: Mutex<HashMap<SiteId, CronView>>,
    /// Where WordPress says that it is, if it was asked.
    addresses: Mutex<HashMap<SiteId, String>>,
}

impl Cron {
    #[must_use]
    pub fn new(
        connections: Arc<ConnectionManager>,
        dispatcher: Arc<Dispatcher>,
        database: Database,
    ) -> Self {
        Self::waiting(connections, dispatcher, database, LONGEST_ANSWER)
    }

    #[must_use]
    pub fn waiting(
        connections: Arc<ConnectionManager>,
        dispatcher: Arc<Dispatcher>,
        database: Database,
        longest_answer: Duration,
    ) -> Self {
        Self {
            connections,
            dispatcher,
            database,
            turns: Semaphore::new(AT_ONCE),
            busy: Mutex::default(),
            changes: broadcast::channel(1).0,
            client: page::client("runs this site's scheduled tasks", longest_answer),
            found: Mutex::default(),
            addresses: Mutex::default(),
        }
    }

    /// Fires after each run.
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// Of one site, or of all live sites that have none of their own.
    pub async fn settings(&self, site: Option<SiteId>) -> Result<CronSettingsView> {
        let all = self.database.cron_settings().await?;
        let shared = all.get(&None).copied().unwrap_or_default();
        let own = site.and_then(|site| all.get(&Some(site)).copied());
        Ok(CronSettingsView { shared, own })
    }

    /// Without settings, the site uses those for all live sites.
    pub async fn set_settings(
        &self,
        site: Option<SiteId>,
        settings: Option<CronSettings>,
    ) -> Result<()> {
        if let Some(site) = site {
            self.connections.site(site)?;
        }
        if let Some(settings) = settings {
            settings.validate().map_err(|problem| {
                harmless(
                    ErrorCode::InvalidInput,
                    format!("WPKeep can't use these settings: {problem}."),
                )
            })?;
        }
        self.database.save_cron_settings(site, settings).await
    }

    /// Starts the automatic runs whose time has come, and doesn't wait for
    /// them. A site that wasn't asked since WPKeep opened is due at once.
    pub async fn start_due(self: &Arc<Self>) -> Result<()> {
        let settings = self.database.cron_settings().await?;
        if self.client.is_none() || settings.values().all(|settings| settings.every.is_none()) {
            return Ok(());
        }
        let now = OffsetDateTime::now_utc();
        for snapshot in self.connections.sites() {
            let site = snapshot.site;
            let every = match settings.get(&Some(site.id)) {
                Some(own) => own.every,
                // A copy for testing can hold the tasks of real customers.
                None if site.environment == Environment::Production => {
                    settings.get(&None).and_then(|shared| shared.every)
                }
                None => None,
            };
            let Some(every) = every.filter(|_| !site.paused) else {
                continue;
            };
            // The clock of the computer can also be set back.
            let is_fresh = self.last(site.id).is_some_and(|last| {
                (now - last.asked_at).unsigned_abs() < Duration::from_secs(u64::from(every) * 60)
            });
            if is_fresh || !self.busy().insert(site.id) {
                continue;
            }
            let this = self.clone();
            tokio::spawn(async move {
                this.run_unattended(site.id).await;
                this.busy().remove(&site.id);
            });
        }
        Ok(())
    }

    async fn run_unattended(&self, site: SiteId) {
        let _turn = self.turns.acquire().await;
        let (Some(client), Ok(address)) = (&self.client, self.address(site)) else {
            return;
        };
        let mut asked = false;
        let work = async {
            asked = true;
            ask(client, address).await
        };
        let answer = self
            .dispatcher
            .run_beside::<CronRun>(site, Agreement::Standing, work)
            .await;
        // A site that WPKeep is working on is asked soon after that.
        if asked {
            self.keep(site, answer);
        }
    }

    fn keep(&self, site: SiteId, answer: Result<CronRunOutput>) -> CronView {
        let (state, problem) = match answer {
            Ok(CronRunOutput::Asked) => (CronState::Asked, None),
            Ok(CronRunOutput::Working) => (CronState::Working, None),
            Ok(CronRunOutput::Ran) => (CronState::Ran, None),
            Ok(CronRunOutput::Locked) => (CronState::Locked, None),
            Err(error) => (CronState::Failed, Some(error.message)),
        };
        let view = CronView {
            state,
            problem,
            asked_at: OffsetDateTime::now_utc(),
        };
        self.found().insert(site, view.clone());
        // Nobody listens in tests.
        let _ = self.changes.send(());
        view
    }

    /// How WPKeep last asked this site, since the app started.
    #[must_use]
    pub fn last(&self, site: SiteId) -> Option<CronView> {
        self.found().get(&site).cloned()
    }

    /// Remembers where WordPress is, for a site that has it in a folder.
    pub fn learn(&self, site: SiteId, status: &CronStatusOutput) {
        let mut addresses = self.addresses();
        match &status.address {
            Some(address) => addresses.insert(site, address.clone()),
            None => addresses.remove(&site),
        };
    }

    /// Runs what is overdue. Fails only if WPKeep didn't ask the site.
    pub async fn run(
        &self,
        site: SiteId,
        confirmation: Option<&ConfirmationToken>,
    ) -> Result<CronView> {
        let client = self.client.as_ref().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::Unsupported,
                "WPKeep can't open websites on this computer.",
            )
        })?;
        let address = self.address(site)?;
        let mut asked = false;
        let work = async {
            asked = true;
            ask(client, address).await
        };
        let answer = self
            .dispatcher
            .run_beside::<CronRun>(site, Agreement::Now(confirmation), work)
            .await;
        match answer {
            Err(error) if !asked => Err(error),
            answer => Ok(self.keep(site, answer)),
        }
    }

    /// What to add to the server's own cron, so that it also works while
    /// WPKeep is closed.
    pub fn server_line(&self, site: SiteId) -> Result<String> {
        // The shell reads what is in the quotes as it is, and cron turns an
        // unmarked percent sign into a new line.
        let address = self
            .address(site)?
            .as_str()
            .replace('\'', "%27")
            .replace('%', "\\%");
        Ok(format!("*/5 * * * * curl -fsS -o /dev/null '{address}'"))
    }

    fn address(&self, site: SiteId) -> Result<Url> {
        let home = self.connections.site(site)?.site.url;
        let known = self.addresses().get(&site).cloned();
        cron_address(&home, known.as_deref()).ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This site's address can't be opened. Change it first.",
            )
        })
    }

    fn found(&self) -> MutexGuard<'_, HashMap<SiteId, CronView>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn busy(&self) -> MutexGuard<'_, HashSet<SiteId>> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn addresses(&self) -> MutexGuard<'_, HashMap<SiteId, String>> {
        self.addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Only the folder is taken from what WordPress says. A site isn't trusted,
/// and must not send WPKeep to another server.
fn cron_address(home: &str, wordpress: Option<&str>) -> Option<Url> {
    let mut address = Url::parse(home).ok()?;
    if !matches!(address.scheme(), "http" | "https") {
        return None;
    }
    let bare = |url: &Url| {
        url.host_str()
            .map(|host| host.trim_start_matches("www.").to_owned())
    };
    let folder = wordpress
        .and_then(|other| Url::parse(other).ok())
        .filter(|other| bare(other) == bare(&address))
        .map_or_else(
            || address.path().to_owned(),
            |other| other.path().to_owned(),
        );
    address.set_path(&format!("{}/wp-cron.php", folder.trim_end_matches('/')));
    // Without a value, WordPress sets its own lock.
    address.set_query(Some("doing_wp_cron"));
    address.set_fragment(None);
    Some(address)
}

/// Blocked addresses are left to the site's connections.
async fn ask(client: &Client, address: Url) -> Result<Beside<CronRunOutput>> {
    let answer = match client.get(address).send().await {
        Ok(answer) => judge(answer).await,
        // The request arrived, and the tasks take longer than WPKeep waits.
        Err(error) if error.is_timeout() && !error.is_connect() => Ok(CronRunOutput::Working),
        Err(error) if error.is_redirect() => Err(harmless(
            ErrorCode::InvalidResponse,
            "The site sends WPKeep in a circle instead of running its tasks.",
        )),
        Err(error) => Err(harmless(ErrorCode::ConnectionLost, page::no_answer(&error))),
    };
    match answer {
        Ok(output) => Ok(Beside::Done(output)),
        Err(error)
            if matches!(
                error.code,
                ErrorCode::RequestRejected | ErrorCode::InvalidResponse
            ) =>
        {
            Ok(Beside::NoWayIn(error))
        }
        Err(error) => Err(error),
    }
}

async fn judge(mut answer: Response) -> Result<CronRunOutput> {
    let status = answer.status();
    let code = status.as_u16();
    if answer.headers().contains_key("cf-mitigated") || matches!(code, 401 | 403 | 406 | 429) {
        return Err(harmless(
            ErrorCode::RequestRejected,
            format!("The site or its firewall refused WPKeep (error {code}), so no task ran."),
        ));
    }
    if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
        return Err(not_there());
    }
    if status.is_server_error() {
        return Err(WpKeepError::new(
            ErrorCode::WordpressError,
            Effect::Unknown,
            format!(
                "The site stopped with an error (error {code}). A task may have crashed, and the ones after it have to wait. Try again in a minute."
            ),
        ));
    }
    // Some sites send every address they don't like to their home page.
    if !status.is_success() || !answer.url().path().ends_with("/wp-cron.php") {
        return Err(not_there());
    }
    let mut text = Vec::new();
    while text.len() < MOST_BYTES {
        match answer.chunk().await {
            Ok(Some(part)) => text.extend_from_slice(&part),
            Ok(None) => break,
            Err(error) if error.is_timeout() => return Ok(CronRunOutput::Working),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&text).to_lowercase();
    if text.contains("<html") || text.contains("<!doctype") {
        return Err(not_there());
    }
    Ok(CronRunOutput::Asked)
}

fn not_there() -> WpKeepError {
    harmless(
        ErrorCode::InvalidResponse,
        "WordPress didn't answer at wp-cron.php, so no task ran. A security plugin or the server may block that address.",
    )
}

fn harmless(code: ErrorCode, message: impl Into<String>) -> WpKeepError {
    WpKeepError::harmless(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_folder_comes_from_wordpress() {
        let address = |home, wordpress| cron_address(home, wordpress).map(String::from);
        let usual = "https://a.test/wp-cron.php?doing_wp_cron";
        for (home, wordpress, expected) in [
            ("https://a.test", None, usual),
            ("https://a.test/?x=1#y", None, usual),
            (
                "https://a.test/blog/",
                None,
                "https://a.test/blog/wp-cron.php?doing_wp_cron",
            ),
            (
                "https://a.test",
                Some("http://www.a.test/wp"),
                "https://a.test/wp/wp-cron.php?doing_wp_cron",
            ),
            ("https://a.test", Some("http://192.168.0.1/admin"), usual),
            ("https://a.test", Some("nonsense"), usual),
        ] {
            assert_eq!(address(home, wordpress).as_deref(), Some(expected));
        }
        assert_eq!(address("ftp://a.test", None), None);
    }
}
