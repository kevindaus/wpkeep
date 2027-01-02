//! Installs several updates on one site, with one backup before and a look at
//! the site after each. ADR 37 and 41 have the
//! rules.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde_json::Value;
use time::OffsetDateTime;
use tokio::sync::{
    Semaphore,
    broadcast::{self, error::RecvError},
};
use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{
        BackupId, Connection, ConnectionExt, Effect, ErrorCode, ExecuteOptions, Operation, Result,
        SiteId, Validate, WpKeepError,
    },
    operations::{
        Dispatcher, Hold, NoInput, PluginsList, PluginsPutBack, PluginsUpdate, PutBackInput,
        SiteCheck, SystemInfo, ThemesList, ThemesPutBack, ThemesUpdate, UpdateInput,
        WordpressUpdate, WordpressUpdateInput,
    },
};
use wpkeep_infra::{Database, SavedAnswer};

use crate::{
    backups::Backups,
    uptime::Uptime,
    views::{UpdateItem, UpdateKind, UpdateRunStage, UpdateRunView, UpdateState, UptimeState},
};

/// Different servers. The sites on one server take turns.
const MOST_AT_ONCE: usize = 3;
const MOST_ITEMS: usize = 2000;

pub struct UpdateRuns {
    dispatcher: Arc<Dispatcher>,
    connections: Arc<ConnectionManager>,
    backups: Arc<Backups>,
    uptime: Arc<Uptime>,
    database: Database,
    /// The runs of this session. A new one takes the place of the last.
    runs: Mutex<HashMap<SiteId, Run>>,
    servers: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    places: Semaphore,
    changes: broadcast::Sender<()>,
}

struct Run {
    view: UpdateRunView,
    cancel: CancellationToken,
    backup: Option<BackupId>,
}

/// Why a run ended before its last update.
enum End {
    Stopped,
    Failed(String),
}

impl UpdateRuns {
    #[must_use]
    pub fn new(
        dispatcher: Arc<Dispatcher>,
        connections: Arc<ConnectionManager>,
        backups: Arc<Backups>,
        uptime: Arc<Uptime>,
        database: Database,
    ) -> Self {
        Self {
            dispatcher,
            connections,
            backups,
            uptime,
            database,
            runs: Mutex::default(),
            servers: Mutex::default(),
            places: Semaphore::new(MOST_AT_ONCE),
            changes: broadcast::channel(16).0,
        }
    }

    /// Says that a run got further or ended.
    #[must_use]
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// How the runs of this session went.
    #[must_use]
    pub fn list(&self) -> Vec<UpdateRunView> {
        self.runs().values().map(|run| run.view.clone()).collect()
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.runs().values().any(|run| run.view.stage.is_active())
    }

    /// Starts a run and returns at once. The user agreed to exactly these
    /// updates.
    pub fn start(self: &Arc<Self>, site: SiteId, items: Vec<UpdateItem>) -> Result<()> {
        check(&items)?;
        let snapshot = self.connections.site(site)?;
        if snapshot.site.paused {
            return Err(WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "This site is paused.",
            ));
        }
        if self.backups.is_busy(site) {
            return Err(WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "WPKeep is backing up or restoring this site. Try again after that.",
            ));
        }
        // Fails if another run has the site.
        let hold = self.dispatcher.hold(site)?;
        let cancel = CancellationToken::new();
        let view = UpdateRunView {
            site,
            stage: UpdateRunStage::Waiting,
            items: items
                .into_iter()
                .map(|item| UpdateItem {
                    state: UpdateState::Waiting,
                    message: None,
                    ..item
                })
                .collect(),
            problem: None,
        };
        self.runs().insert(
            site,
            Run {
                view,
                cancel: cancel.clone(),
                backup: None,
            },
        );
        self.tell();
        let runs = self.clone();
        tokio::spawn(async move {
            let end = runs.work(site, &hold, &cancel).await;
            // Before anybody hears that it is over.
            drop(hold);
            runs.finish(site, end);
        });
        Ok(())
    }

    /// Waits until the site's run has ended.
    pub async fn wait(&self, site: SiteId) -> Result<UpdateRunView> {
        let mut changes = self.changes();
        loop {
            let view = self.runs().get(&site).map(|run| run.view.clone());
            match view {
                None => {
                    return Err(WpKeepError::harmless(
                        ErrorCode::InvalidInput,
                        "WPKeep isn't updating this site.",
                    ));
                }
                Some(view) if !view.stage.is_active() => return Ok(view),
                // Missing one is fine, because the loop looks for itself.
                Some(view) => {
                    if let Err(RecvError::Closed) = changes.recv().await {
                        return Ok(view);
                    }
                }
            }
        }
    }

    /// Starts no further update. One that began still finishes.
    pub fn stop(&self, site: SiteId) {
        let backup = self.runs().get(&site).and_then(|run| {
            run.cancel.cancel();
            run.backup
        });
        if let Some(backup) = backup {
            self.backups.cancel(backup);
        }
    }

    async fn work(&self, site: SiteId, hold: &Hold, cancel: &CancellationToken) -> Result<(), End> {
        let server = self.server(site);
        // The site's server first. Otherwise one busy server takes all places.
        let turns = async {
            let server = server.lock_owned().await;
            (server, self.places.acquire().await)
        };
        let _turns = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(End::Stopped),
            turns = turns => turns,
        };

        self.reach(site, UpdateRunStage::Checking);
        if let Some(problem) = self.problem(site).await? {
            return Err(End::Failed(format!(
                "The site already had a problem, so WPKeep left it alone. {problem}"
            )));
        }
        if cancel.is_cancelled() {
            return Err(End::Stopped);
        }
        self.back_up(site, cancel).await?;

        let items = self
            .runs()
            .get(&site)
            .map(|run| run.view.items.clone())
            .unwrap_or_default();
        let result = self.update_all(site, &items, hold, cancel).await;
        self.read_again(site).await;
        result
    }

    async fn back_up(&self, site: SiteId, cancel: &CancellationToken) -> Result<(), End> {
        let failed = |error: WpKeepError| match error.code {
            ErrorCode::Cancelled => End::Stopped,
            _ => End::Failed(format!(
                "The site couldn't be backed up, so nothing was updated. {}",
                error.message
            )),
        };
        self.reach(site, UpdateRunStage::BackingUp);
        let Some(backup) = self.backups.start_for_updates(site).await.map_err(failed)? else {
            return Ok(());
        };
        if let Some(run) = self.runs().get_mut(&site) {
            run.backup = Some(backup);
        }
        // The user may have stopped it while it was starting.
        if cancel.is_cancelled() {
            self.backups.cancel(backup);
        }
        self.backups.wait(backup).await.map_err(failed)?;
        if cancel.is_cancelled() {
            return Err(End::Stopped);
        }
        Ok(())
    }

    async fn update_all(
        &self,
        site: SiteId,
        items: &[UpdateItem],
        hold: &Hold,
        cancel: &CancellationToken,
    ) -> Result<(), End> {
        self.reach(site, UpdateRunStage::Updating);
        for (at, item) in items.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(End::Stopped);
            }
            self.mark(site, at, UpdateState::Working, None);
            let Err(error) = self.update(site, item, hold).await else {
                self.mark(site, at, UpdateState::Done, None);
                if let Some(problem) = self.problem(site).await? {
                    let what = format!(
                        "The site has a problem since the update of {}. {problem}",
                        item.label
                    );
                    return Err(self.undo(site, at, item, what, hold).await);
                }
                continue;
            };
            if error.effect == Effect::None {
                // The next one may work, unless the connection is the problem.
                self.mark(site, at, UpdateState::Failed, Some(error.message.clone()));
                if error.code.is_transient() {
                    return Err(End::Failed(error.message));
                }
            } else if error.effect == Effect::Partial {
                let what = format!("The update of {} went wrong. {}", item.label, error.message);
                self.mark(site, at, UpdateState::Unsure, Some(error.message));
                return Err(self.undo(site, at, item, what, hold).await);
            } else {
                self.mark(site, at, UpdateState::Unsure, Some(error.message));
                return Err(End::Failed(format!(
                    "Nobody knows how the update of {} ended, so WPKeep made no others.",
                    item.label
                )));
            }
        }
        Ok(())
    }

    async fn update(&self, site: SiteId, item: &UpdateItem, hold: &Hold) -> Result<()> {
        let UpdateItem { from, to, .. } = item.clone();
        let (operation, input) = match item.kind {
            UpdateKind::Wordpress => (
                WordpressUpdate::ID,
                serde_json::to_value(WordpressUpdateInput { from, to }),
            ),
            kind => (
                if kind == UpdateKind::Plugin {
                    PluginsUpdate::ID
                } else {
                    ThemesUpdate::ID
                },
                serde_json::to_value(UpdateInput {
                    name: item.name.clone(),
                    from,
                    to,
                }),
            ),
        };
        let input = input.map_err(|_| cant_describe())?;
        let options = ExecuteOptions {
            // The user agreed when the run started.
            confirmation: Some(self.dispatcher.confirm(site, &operation, input.clone())?),
            hold: Some(hold.id()),
            ..ExecuteOptions::default()
        };
        let connection = self.dispatcher.connection(site)?;
        let outcome = connection.execute_raw(&operation, input, options).await;
        outcome.result.map(|_| ())
    }

    /// Puts the old version of a plugin or theme back. The site worked just
    /// before this update, so nothing else can be the reason. Answers how the
    /// run ends, which it does in any case.
    async fn undo(
        &self,
        site: SiteId,
        at: usize,
        item: &UpdateItem,
        what: String,
        hold: &Hold,
    ) -> End {
        if item.kind == UpdateKind::Wordpress {
            // The database may be new, and the old WordPress can't read that.
            return End::Failed(format!("{what} WPKeep can't go back to the old WordPress."));
        }
        if let Err(error) = self.put_back(site, item, hold).await {
            return End::Failed(format!(
                "{what} WPKeep couldn't put the old version back. {}",
                error.message
            ));
        }
        self.mark(site, at, UpdateState::PutBack, None);
        End::Failed(match self.problem(site).await {
            Ok(None) => {
                format!("{what} WPKeep put the old version back, and the site works again.")
            }
            Ok(Some(problem)) => format!(
                "{what} WPKeep put the old version back, but the site still has a problem. {problem}"
            ),
            Err(End::Failed(reason)) => {
                format!("{what} WPKeep put the old version back. {reason}")
            }
            Err(End::Stopped) => format!("{what} WPKeep put the old version back."),
        })
    }

    async fn put_back(&self, site: SiteId, item: &UpdateItem, hold: &Hold) -> Result<()> {
        let backup = self.runs().get(&site).and_then(|run| run.backup);
        let backup = backup.ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "Backups before updates are off for this site.",
            )
        })?;
        let (operation, folder) = if item.kind == UpdateKind::Plugin {
            (PluginsPutBack::ID, "plugins")
        } else {
            (ThemesPutBack::ID, "themes")
        };
        let input = PutBackInput {
            name: item.name.clone(),
            version: item.from.clone(),
        };
        let content = self.backups.one_of(backup, folder, input.item()).await?;
        let input = serde_json::to_value(input).map_err(|_| cant_describe())?;
        let options = ExecuteOptions {
            // Part of what the user agreed to when the run started.
            confirmation: Some(self.dispatcher.confirm(site, &operation, input.clone())?),
            hold: Some(hold.id()),
            restore: Some(Arc::new(content)),
            ..ExecuteOptions::default()
        };
        let connection = self.dispatcher.connection(site)?;
        let outcome = connection.execute_raw(&operation, input, options).await;
        outcome.result.map(|_| ())
    }

    /// What is wrong with the site, if anything is. Fails if nobody can tell.
    async fn problem(&self, site: SiteId) -> Result<Option<String>, End> {
        let unknown = |error: WpKeepError| {
            End::Failed(format!("WPKeep couldn't check the site. {}", error.message))
        };
        let connection = self.dispatcher.connection(site).map_err(unknown)?;
        let found = connection
            .execute::<SiteCheck>(NoInput {}, ExecuteOptions::default())
            .await;
        if let Some(problem) = found.result.map_err(unknown)?.problem {
            return Ok(Some(problem));
        }
        // An answer that says nothing doesn't count against the site. A
        // firewall may keep WPKeep out while visitors get in.
        let page = self.uptime.check_twice(site).await.map_err(unknown)?;
        Ok(page
            .filter(|page| page.state == UptimeState::Down)
            .map(|page| {
                format!(
                    "Its home page doesn't work. {}",
                    page.problem.unwrap_or_default()
                )
            }))
    }

    /// So that the lists show what the site has now.
    async fn read_again(&self, site: SiteId) {
        let Ok(connection) = self.dispatcher.connection(site) else {
            return;
        };
        for operation in [
            SystemInfo::ID,
            PluginsList::ID,
            ThemesList::ID,
            SiteCheck::ID,
        ] {
            let outcome = connection
                .execute_raw(
                    &operation,
                    Value::Object(serde_json::Map::new()),
                    ExecuteOptions::default(),
                )
                .await;
            let Ok(answer) = outcome.result else { continue };
            let saved = SavedAnswer {
                site,
                operation,
                answer,
                read_at: OffsetDateTime::now_utc(),
            };
            if self.database.save_answer(saved).await.is_err() {
                tracing::warn!("an answer could not be kept");
            }
        }
    }

    fn finish(&self, site: SiteId, end: Result<(), End>) {
        if let Some(run) = self.runs().get_mut(&site) {
            for item in &mut run.view.items {
                if item.state == UpdateState::Waiting {
                    item.state = UpdateState::NotStarted;
                }
            }
            (run.view.stage, run.view.problem) = match end {
                Ok(()) => (UpdateRunStage::Done, None),
                Err(End::Stopped) => (UpdateRunStage::Stopped, None),
                Err(End::Failed(problem)) => (UpdateRunStage::Failed, Some(problem)),
            };
            tracing::info!(%site, stage = ?run.view.stage, "updates ended");
        }
        self.tell();
    }

    fn reach(&self, site: SiteId, stage: UpdateRunStage) {
        if let Some(run) = self.runs().get_mut(&site) {
            run.view.stage = stage;
        }
        self.tell();
    }

    fn mark(&self, site: SiteId, at: usize, state: UpdateState, message: Option<String>) {
        if let Some(item) = self
            .runs()
            .get_mut(&site)
            .and_then(|run| run.view.items.get_mut(at))
        {
            item.state = state;
            item.message = message;
        }
        self.tell();
    }

    fn server(&self, site: SiteId) -> Arc<tokio::sync::Mutex<()>> {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        servers
            .entry(self.backups.server(site))
            .or_default()
            .clone()
    }

    fn tell(&self) {
        // Nobody may be listening, as in a test.
        let _ = self.changes.send(());
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<SiteId, Run>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn cant_describe() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, "This update can't be described.")
}

/// Before anything starts, so that no run ends halfway for this.
fn check(items: &[UpdateItem]) -> Result<()> {
    let is_usable = |item: &UpdateItem| {
        let UpdateItem { from, to, .. } = item.clone();
        match item.kind {
            UpdateKind::Wordpress => WordpressUpdateInput { from, to }.validate(),
            _ => UpdateInput {
                name: item.name.clone(),
                from,
                to,
            }
            .validate(),
        }
        .is_ok()
    };
    // A plugin may not fit a new WordPress yet, so that comes last.
    let in_order = items.is_sorted_by_key(|item| item.kind);
    if items.is_empty() || items.len() > MOST_ITEMS || !in_order || !items.iter().all(is_usable) {
        return Err(WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "This list of updates isn't valid.",
        ));
    }
    Ok(())
}
