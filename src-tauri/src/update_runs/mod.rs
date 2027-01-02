//! Installs several updates on one site, with one backup before and a look at
//! the site after each. ADR 37, 38 and 41 have the rules.

mod choose;
mod schedule;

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
        RunId, SiteId, Validate, WpKeepError,
    },
    operations::{
        Dispatcher, Hold, NoInput, PluginsList, PluginsPutBack, PluginsUpdate, PutBackInput,
        SiteCheck, SystemInfo, ThemesList, ThemesPutBack, ThemesUpdate, UpdateInput, UpdateKind,
        UpdateSettings, WordpressUpdate, WordpressUpdateInput,
    },
};
use wpkeep_infra::{Database, SavedAnswer, UpdateRunRecord};

use crate::{
    backups::Backups,
    uptime::Uptime,
    views::{UpdateItem, UpdateRunStage, UpdateRunView, UpdateState, UpdatedBy, UptimeState},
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
    /// Like `changes`, without the progress of the ones that run.
    outcomes: broadcast::Sender<()>,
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
    /// Also ends the runs that were cut off when the app closed.
    pub async fn open(
        dispatcher: Arc<Dispatcher>,
        connections: Arc<ConnectionManager>,
        backups: Arc<Backups>,
        uptime: Arc<Uptime>,
        database: Database,
    ) -> Result<Self> {
        for run in database.unfinished_update_runs().await? {
            end_cut_off(&database, run).await?;
        }
        Ok(Self {
            dispatcher,
            connections,
            backups,
            uptime,
            database,
            runs: Mutex::default(),
            servers: Mutex::default(),
            places: Semaphore::new(MOST_AT_ONCE),
            changes: broadcast::channel(16).0,
            outcomes: broadcast::channel(16).0,
        })
    }

    /// Says that a run got further or ended.
    #[must_use]
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// Says that a run ended, or that what WPKeep does by itself changed.
    #[must_use]
    pub fn outcomes(&self) -> broadcast::Receiver<()> {
        self.outcomes.subscribe()
    }

    /// The runs of a site that WPKeep remembers, the newest first.
    pub async fn history(&self, site: SiteId) -> Result<Vec<UpdateRunView>> {
        let saved = self.database.update_runs(site).await?;
        let now = self.view(site);
        let mut runs: Vec<_> = saved.into_iter().filter_map(read).collect();
        if let Some(now) = now
            && let Some(run) = runs.iter_mut().find(|run| run.id == now.id)
        {
            // Not every step of a run is saved.
            *run = now;
        }
        Ok(runs)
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
        self.begin(site, items, None)
    }

    /// Without settings, the user chose the items. With them, the run finds
    /// out itself what there is to update.
    fn begin(
        self: &Arc<Self>,
        site: SiteId,
        items: Vec<UpdateItem>,
        settings: Option<UpdateSettings>,
    ) -> Result<()> {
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
            id: RunId::random(),
            site,
            by: if settings.is_some() {
                UpdatedBy::Schedule
            } else {
                UpdatedBy::Hand
            },
            started_at: OffsetDateTime::now_utc(),
            ended_at: None,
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
            let was_open = !runs.connections.open_sessions(site).is_empty();
            let is_planned = settings.is_some();
            let end = match runs.save(site).await {
                Ok(()) => runs.work(site, settings, &hold, &cancel).await,
                // Without a record, nobody would know what was tried.
                Err(error) => Err(End::Failed(error.message)),
            };
            runs.finish(site, end, hold).await;
            // A night with a hundred sites must not leave a hundred connections.
            if is_planned && !was_open {
                runs.connections.disconnect(site);
            }
        });
        Ok(())
    }

    /// Waits until the site's run has ended.
    pub async fn wait(&self, site: SiteId) -> Result<UpdateRunView> {
        let mut changes = self.changes();
        loop {
            match self.view(site) {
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

    async fn work(
        &self,
        site: SiteId,
        settings: Option<UpdateSettings>,
        hold: &Hold,
        cancel: &CancellationToken,
    ) -> Result<(), End> {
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
        if let Some(settings) = settings {
            let items = self.find(site, &settings).await?;
            if items.is_empty() {
                return Ok(());
            }
            if let Some(run) = self.runs().get_mut(&site) {
                run.view.items = items;
            }
            self.tell();
        }
        if let Some(problem) = self.problem(site).await? {
            return Err(End::Failed(format!(
                "The site already had a problem, so WPKeep left it alone. {problem}"
            )));
        }
        if cancel.is_cancelled() {
            return Err(End::Stopped);
        }
        self.back_up(site, cancel).await?;

        let items = self.view(site).map(|run| run.items).unwrap_or_default();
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
            // If WPKeep ends now, the next start must know about this one.
            if let Err(error) = self.save(site).await {
                self.mark(site, at, UpdateState::NotStarted, None);
                return Err(End::Failed(error.message));
            }
            let Err(error) = self.update(site, item, hold).await else {
                match self.problem(site).await {
                    Ok(None) => self.mark(site, at, UpdateState::Done, None),
                    Ok(Some(problem)) => {
                        let what = format!(
                            "The site has a problem since the update of {}. {problem}",
                            item.label
                        );
                        let broke = "The site has a problem since then.".to_owned();
                        self.mark(site, at, UpdateState::Unsure, Some(broke));
                        return Err(self.undo(site, at, item, what, hold).await);
                    }
                    Err(end) => {
                        let unknown = "WPKeep couldn't check the site after it.".to_owned();
                        self.mark(site, at, UpdateState::Unsure, Some(unknown));
                        return Err(end);
                    }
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

    /// Saves how it went, and only then lets anybody hear that it is over.
    async fn finish(&self, site: SiteId, end: Result<(), End>, hold: Hold) {
        let Some(mut view) = self.view(site) else {
            return;
        };
        for item in &mut view.items {
            if item.state == UpdateState::Waiting {
                item.state = UpdateState::NotStarted;
            }
        }
        (view.stage, view.problem) = match end {
            Ok(()) => (UpdateRunStage::Done, None),
            Err(End::Stopped) => (UpdateRunStage::Stopped, None),
            Err(End::Failed(problem)) => (UpdateRunStage::Failed, Some(problem)),
        };
        view.ended_at = Some(OffsetDateTime::now_utc());
        tracing::info!(%site, stage = ?view.stage, "updates ended");
        if save_end(&self.database, &view).await.is_err() {
            // The next start finds it unfinished.
            tracing::error!(%site, "the updates could not be added to the history");
        }
        drop(hold);
        if let Some(run) = self.runs().get_mut(&site) {
            run.view = view;
        }
        self.tell();
        self.tell_outcome();
    }

    async fn save(&self, site: SiteId) -> Result<()> {
        match self.view(site) {
            Some(view) => self.database.save_update_run(record(&view)?).await,
            None => Ok(()),
        }
    }

    fn view(&self, site: SiteId) -> Option<UpdateRunView> {
        self.runs().get(&site).map(|run| run.view.clone())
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

    fn tell_outcome(&self) {
        let _ = self.outcomes.send(());
    }

    fn runs(&self) -> MutexGuard<'_, HashMap<SiteId, Run>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A site that an update may have broken waits for the user. That is also true
/// if the old version is back.
fn needs_a_look(run: &UpdateRunView) -> bool {
    let is_bad = |item: &UpdateItem| {
        matches!(
            item.state,
            UpdateState::Working | UpdateState::Unsure | UpdateState::PutBack
        )
    };
    run.items.iter().any(is_bad)
}

async fn save_end(database: &Database, view: &UpdateRunView) -> Result<()> {
    if needs_a_look(view) {
        let why = view.problem.clone().unwrap_or_default();
        database.stop_updates(view.site, why).await?;
    }
    database.save_update_run(record(view)?).await
}

async fn end_cut_off(database: &Database, run: UpdateRunRecord) -> Result<()> {
    let mut problem = "WPKeep was closed before the updates were done.".to_owned();
    let Some(mut view) = read(run.clone()) else {
        // Written by another version. It must not come up again each time.
        let run = UpdateRunRecord {
            ended_at: Some(run.started_at),
            ..run
        };
        return database.save_update_run(run).await;
    };
    for item in &mut view.items {
        match item.state {
            UpdateState::Waiting => item.state = UpdateState::NotStarted,
            UpdateState::Working => {
                item.state = UpdateState::Unsure;
                let what = "WPKeep was closed during this update.";
                item.message = Some(what.to_owned());
                problem = format!(
                    "WPKeep was closed during the update of {}, so nobody knows how it ended.",
                    item.label
                );
            }
            _ => {}
        }
    }
    view.stage = UpdateRunStage::Failed;
    view.problem = Some(problem);
    // Nobody knows when it really ended.
    view.ended_at = Some(OffsetDateTime::now_utc());
    save_end(database, &view).await
}

fn record(view: &UpdateRunView) -> Result<UpdateRunRecord> {
    let did_something = |item: &UpdateItem| {
        !matches!(
            item.state,
            UpdateState::Waiting | UpdateState::NotStarted | UpdateState::Failed
        )
    };
    Ok(UpdateRunRecord {
        id: view.id,
        site: view.site,
        by_schedule: view.by == UpdatedBy::Schedule,
        started_at: view.started_at,
        ended_at: view.ended_at,
        has_failed: view.stage == UpdateRunStage::Failed && !view.items.iter().any(did_something),
        is_empty: view.stage == UpdateRunStage::Done && view.items.is_empty(),
        run: serde_json::to_value(view).map_err(|_| cant_describe())?,
    })
}

/// Nothing for one that another version wrote in its own way.
fn read(run: UpdateRunRecord) -> Option<UpdateRunView> {
    serde_json::from_value(run.run).ok()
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
