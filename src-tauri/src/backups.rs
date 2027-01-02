//! Makes backups of sites and looks after their history. ADR 21 has the rules.

mod restore;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use jiff::ZonedDateTime;
use time::{OffsetDateTime, macros::format_description};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{
        AdapterKind, BackupId, ConnectionExt, ErrorCode, ExecuteOptions, Operation, Progress,
        Result, SiteId, Validate, WpKeepError,
    },
    operations::{
        BackupSchedule, BackupScope, BackupSettings, Dispatcher, NoInput, PluginsList, SiteBackup,
        SiteBackupInput, SystemInfo,
    },
};
use wpkeep_infra::{
    BackupAbout, BackupContent, BackupContents, BackupFile, BackupRecord, BackupState, Database,
    EncryptedCredentials, RecoveryCode, SavedBackupSettings, StartedBy, about_backup, check_backup,
    free_space, not_a_code, remove_backup_file, save_backup_as_zip,
};
use wpkeep_ssh::SshSettings;

use crate::{
    backup_schedule::{Attempt, is_due},
    views::{
        BackupProgress, BackupSettingsView, BackupStage, BackupView, RecoveryCodeView,
        SiteBackupView,
    },
};

const FOLDER: &str = "backups";
const ENDING: &str = "wpkeep-backup";
const LONGEST_FOLDER_NAME: usize = 40;
/// How often the window hears about progress.
const TELL_EVERY: Duration = Duration::from_millis(400);

/// Scheduled ones. The others wait until one of them ends, so that a backup
/// that the user starts never waits behind a hundred of them.
const MOST_AT_ONCE: usize = 3;
/// Asking a locked vault can put a question on the screen each time.
const ASK_VAULT_EVERY: Duration = Duration::from_secs(30 * 60);

pub struct Backups {
    dispatcher: Arc<Dispatcher>,
    connections: Arc<ConnectionManager>,
    database: Database,
    credentials: Arc<EncryptedCredentials>,
    folder: PathBuf,
    running: Mutex<HashMap<BackupId, Running>>,
    /// Two backups at once would slow every site on a server down.
    servers: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    changes: broadcast::Sender<()>,
    /// Like `changes`, without the progress of the ones that run.
    outcomes: broadcast::Sender<()>,
    /// When the vault last kept the recovery code from a scheduled backup.
    vault_refused: Mutex<Option<Instant>>,
    restores: Mutex<restore::Restores>,
}

struct Running {
    site: SiteId,
    server: String,
    started_by: StartedBy,
    progress: BackupProgress,
    cancel: CancellationToken,
    told_at: Instant,
}

/// What a backup that worked brought.
struct Done {
    size: u64,
    contents: BackupContents,
    changed_files: u32,
}

impl Backups {
    /// Also tidies up after backups that were cut off when the app closed.
    pub async fn open(
        folder: &Path,
        dispatcher: Arc<Dispatcher>,
        connections: Arc<ConnectionManager>,
        database: Database,
        credentials: Arc<EncryptedCredentials>,
    ) -> Result<Self> {
        for mut backup in database.unfinished_backups().await? {
            // If it can't be removed now, it can when the user deletes the row.
            let _ = remove_backup_file(&backup.file);
            backup.state = BackupState::Failed;
            backup.problem = Some("WPKeep was closed before the backup was done.".to_owned());
            database.save_backup(&backup).await?;
        }
        Ok(Self {
            dispatcher,
            connections,
            database,
            credentials,
            folder: folder.join(FOLDER),
            running: Mutex::default(),
            servers: Mutex::default(),
            changes: broadcast::channel(16).0,
            outcomes: broadcast::channel(16).0,
            vault_refused: Mutex::default(),
            restores: Mutex::default(),
        })
    }

    /// Says that the history or the progress of any backup changed.
    #[must_use]
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// Says that a backup ended or was deleted, or that settings changed.
    #[must_use]
    pub fn outcomes(&self) -> broadcast::Receiver<()> {
        self.outcomes.subscribe()
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.running().is_empty() || self.restores().values().any(restore::Restoring::is_active)
    }

    /// Starts a backup and returns at once. The history shows how it goes.
    pub async fn start(self: &Arc<Self>, site: SiteId, by: StartedBy) -> Result<BackupId> {
        if self.is_restoring(site) {
            return Err(refused("WPKeep is restoring this site."));
        }
        if self.dispatcher.is_held(site) {
            return Err(refused("WPKeep is updating this site."));
        }
        let saved = self.settings_for(site).await?;
        self.start_with(site, by, saved).await
    }

    /// One for all updates of a run, which has the site to itself. Nothing if
    /// the user turned backups before updates off.
    pub async fn start_for_updates(self: &Arc<Self>, site: SiteId) -> Result<Option<BackupId>> {
        let saved = self.settings_for(site).await?;
        if !saved.settings.before_update {
            return Ok(None);
        }
        self.start_with(site, StartedBy::Update, saved)
            .await
            .map(Some)
    }

    /// One plugin or theme as a finished backup has it. `folder` is `plugins`
    /// or `themes`.
    pub(crate) async fn one_of(
        &self,
        id: BackupId,
        folder: &'static str,
        item: &str,
    ) -> Result<BackupContent> {
        let backup = self.finished(id).await?;
        if backup.state != BackupState::Complete {
            return Err(refused("The backup isn't complete."));
        }
        let code = || async { Ok::<_, WpKeepError>(self.credentials.recovery_code().await?.code) };
        let copied = about_backup(&backup.file, code().await?).await?.copied;
        if copied.scope == BackupScope::Database {
            return Err(refused("The backup has only the database."));
        }
        let place = format!("{folder}/{item}");
        if copied
            .leave_out
            .iter()
            .any(|pattern| may_match_in(pattern, &place))
        {
            return Err(refused("The backup settings leave out a part of it."));
        }
        Ok(BackupContent::open_one(
            &backup.file,
            code().await?,
            folder,
            item,
        ))
    }

    /// Whether a backup or a restore of this site waits or runs.
    #[must_use]
    pub fn is_busy(&self, site: SiteId) -> bool {
        self.is_restoring(site) || self.running().values().any(|one| one.site == site)
    }

    async fn start_with(
        self: &Arc<Self>,
        site: SiteId,
        by: StartedBy,
        saved: SavedBackupSettings,
    ) -> Result<BackupId> {
        let snapshot = self.connections.site(site)?;
        if !self.credentials.recovery_code().await?.is_saved {
            return Err(refused("Save your recovery code before the first backup."));
        }
        let id = BackupId::random();
        let started_at = OffsetDateTime::now_utc();
        let backup = BackupRecord {
            id,
            site_id: site,
            site_name: snapshot.site.name.clone(),
            started_by: by,
            scope: saved.settings.scope,
            state: BackupState::Running,
            problem: None,
            started_at,
            ended_at: None,
            file: self
                .folder(&saved)
                .join(file_name(&snapshot.site.name, site, id, started_at)),
            size: 0,
            contents: BackupContents::default(),
            changed_files: 0,
            wordpress_version: None,
            plugins: None,
            is_kept: false,
        };
        let cancel = CancellationToken::new();
        {
            let mut running = self.running();
            if running.values().any(|other| other.site == site) {
                return Err(refused("WPKeep is already backing up this site."));
            }
            running.insert(
                id,
                Running {
                    site,
                    server: self.server(site),
                    started_by: by,
                    progress: BackupProgress::at(BackupStage::Waiting),
                    cancel: cancel.clone(),
                    told_at: Instant::now(),
                },
            );
        }
        if let Err(error) = self.database.save_backup(&backup).await {
            self.running().remove(&id);
            return Err(error);
        }
        self.tell();
        let backups = self.clone();
        tokio::spawn(async move { backups.work(backup, saved, cancel).await });
        Ok(id)
    }

    /// Waits until the backup has ended. Fails if it isn't complete then.
    pub async fn wait(&self, id: BackupId) -> Result<()> {
        let mut outcomes = self.outcomes();
        while self.running().contains_key(&id) {
            // Missing one is fine, because the loop looks for itself.
            if let Err(RecvError::Closed) = outcomes.recv().await {
                break;
            }
        }
        let backup = self.finished(id).await?;
        match backup.state {
            BackupState::Complete => Ok(()),
            BackupState::Cancelled => Err(WpKeepError::harmless(
                ErrorCode::Cancelled,
                "The backup was cancelled.",
            )),
            _ => Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                backup.problem.unwrap_or_default(),
            )),
        }
    }

    /// For the list of sites: when each was last backed up, and whether an
    /// update makes a backup first.
    pub async fn overview(&self) -> Result<Vec<SiteBackupView>> {
        let settings = self.database.backup_settings().await?;
        let usual = SavedBackupSettings::default();
        let shared = settings.get(&None).unwrap_or(&usual);
        let mut newest = HashMap::<SiteId, OffsetDateTime>::new();
        for backup in self.database.all_backups().await?.iter().rev() {
            // The disk is only asked about one file for each site.
            if !newest.contains_key(&backup.site_id) && is_here(backup) {
                newest.insert(backup.site_id, backup.started_at);
            }
        }
        let view = |site: SiteId| SiteBackupView {
            site,
            last_at: newest.get(&site).copied(),
            before_update: settings
                .get(&Some(site))
                .unwrap_or(shared)
                .settings
                .before_update,
        };
        let sites = self.connections.sites();
        Ok(sites.iter().map(|one| view(one.site.id)).collect())
    }

    /// Does nothing when the backup has already ended.
    pub fn cancel(&self, id: BackupId) {
        if let Some(running) = self.running().get(&id) {
            running.cancel.cancel();
        }
    }

    /// The newest first.
    pub async fn list(&self, site: SiteId) -> Result<Vec<BackupView>> {
        let backups = self.database.backups(site).await?;
        let running = self.running();
        Ok(backups
            .into_iter()
            .map(|backup| {
                let progress = running.get(&backup.id).map(|now| now.progress.clone());
                BackupView::new(backup, progress)
            })
            .collect())
    }

    /// Whether WPKeep may never delete this one on its own.
    pub async fn keep(&self, id: BackupId, keep: bool) -> Result<()> {
        self.database.keep_backup(id, keep).await?;
        self.tell();
        Ok(())
    }

    pub async fn delete(&self, id: BackupId) -> Result<()> {
        let backup = self.finished(id).await?;
        if self.is_restoring(backup.site_id) {
            return Err(refused(
                "WPKeep is restoring this site. Wait until that is done.",
            ));
        }
        remove_backup_file(&backup.file)?;
        if let Some(folder) = backup.file.parent() {
            // Only works when it is empty, which is the point.
            let _ = std::fs::remove_dir(folder);
        }
        self.database.forget_backup(id).await?;
        self.tell_outcome();
        Ok(())
    }

    /// Where a complete backup is.
    pub async fn file(&self, id: BackupId) -> Result<PathBuf> {
        let backup = self.finished(id).await?;
        if backup.file.is_file() {
            Ok(backup.file)
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "The backup file is gone. It may have been moved or deleted.",
            ))
        }
    }

    /// Opens any backup file, also one from another computer. It needs the
    /// code unless WPKeep has it.
    pub async fn reader(&self, code: Option<&str>) -> Result<RecoveryCode> {
        match code.map(str::trim).filter(|code| !code.is_empty()) {
            Some(code) => RecoveryCode::parse(code).ok_or_else(not_a_code),
            None => Ok(self.credentials.recovery_code().await?.code),
        }
    }

    /// The name that a normal ZIP file made from `file` should have.
    pub async fn zip_name(&self, file: &Path, code: Option<&str>) -> Result<String> {
        let about = about_backup(file, self.reader(code).await?).await?;
        Ok(format!(
            "{} {}.zip",
            plain_name(&about.site),
            about.started_at.date()
        ))
    }

    pub async fn save_as_zip(
        &self,
        file: &Path,
        code: Option<&str>,
        target: &Path,
        cancel: CancellationToken,
    ) -> Result<()> {
        save_backup_as_zip(file, self.reader(code).await?, target, cancel).await
    }

    /// The code is a secret, and the only one that WPKeep ever shows: without
    /// it, a broken computer would take every backup with it.
    pub async fn recovery_code(&self) -> Result<RecoveryCodeView> {
        let saved = self.credentials.recovery_code().await?;
        Ok(RecoveryCodeView {
            code: saved.code.text(),
            is_saved: saved.is_saved,
        })
    }

    pub async fn recovery_code_was_saved(&self) -> Result<()> {
        self.credentials.recovery_code_was_saved().await
    }

    pub async fn enter_recovery_code(&self, code: &str) -> Result<()> {
        self.credentials.enter_recovery_code(code).await
    }

    /// Backups from before can then only be opened with their own code.
    pub async fn replace_recovery_code(&self) -> Result<()> {
        if self.is_running() {
            return Err(refused("Wait until the running backup is done."));
        }
        self.credentials.replace_recovery_code().await
    }

    /// Starts the scheduled backups whose time has come.
    pub async fn start_due(self: &Arc<Self>, now: &ZonedDateTime) -> Result<()> {
        let settings = self.database.backup_settings().await?;
        let has_schedule =
            |saved: &SavedBackupSettings| saved.settings.schedule != BackupSchedule::Never;
        if !settings.values().any(has_schedule) {
            return Ok(());
        }
        let backups = self.database.all_backups().await?;
        let mut attempts = HashMap::<SiteId, Vec<Attempt>>::new();
        for backup in &backups {
            attempts
                .entry(backup.site_id)
                .or_default()
                .push(backup.into());
        }
        let mut due = Vec::new();
        for snapshot in self.connections.sites() {
            let site = snapshot.site.id;
            let Some(saved) = settings.get(&Some(site)).or_else(|| settings.get(&None)) else {
                continue;
            };
            let can_be_copied = snapshot.profiles.iter().any(|profile| {
                profile.enabled && self.connections.handles(&profile.kind, &SiteBackup::ID)
            });
            let so_far = attempts.get(&site).map_or(&[][..], Vec::as_slice);
            if !snapshot.site.paused
                && !self.is_restoring(site)
                && !self.dispatcher.is_held(site)
                && can_be_copied
                && is_due(saved.settings.schedule, saved.scheduled_at, so_far, now)
            {
                due.push(site);
            }
        }
        if due.is_empty() || !self.may_start_alone().await? {
            return Ok(());
        }
        for site in due {
            let server = self.server(site);
            let (scheduled, is_busy) = {
                let running = self.running();
                let scheduled = |one: &&Running| one.started_by == StartedBy::Schedule;
                (
                    running.values().filter(scheduled).count(),
                    running.values().any(|one| one.server == server),
                )
            };
            if scheduled >= MOST_AT_ONCE {
                break;
            }
            // It starts when the other one on its server has ended.
            if !is_busy {
                self.start(site, StartedBy::Schedule).await?;
            }
        }
        Ok(())
    }

    /// Whether work can start that nobody watches: the vault is open, and the
    /// user has the code that opens the backups.
    pub(crate) async fn may_start_alone(&self) -> Result<bool> {
        if !self.vault_may_answer() {
            return Ok(false);
        }
        self.credentials
            .recovery_code()
            .await
            .map(|code| code.is_saved)
            .inspect_err(|_| *self.vault_refused() = Some(Instant::now()))
    }

    /// Whether a backup runs on this server, or waits for it.
    pub(crate) fn uses_server(&self, server: &str) -> bool {
        self.running().values().any(|one| one.server == server)
    }

    /// The sites whose updates make a backup with the plugins and themes in it.
    pub(crate) async fn can_put_back(&self) -> Result<HashMap<SiteId, bool>> {
        let settings = self.database.backup_settings().await?;
        let usual = SavedBackupSettings::default();
        let shared = settings.get(&None).unwrap_or(&usual);
        let can = |site: SiteId| {
            let BackupSettings {
                scope,
                before_update,
                ..
            } = settings.get(&Some(site)).unwrap_or(shared).settings;
            (site, before_update && scope != BackupScope::Database)
        };
        let sites = self.connections.sites();
        Ok(sites.iter().map(|one| can(one.site.id)).collect())
    }

    pub fn vault_unlocked(&self) {
        *self.vault_refused() = None;
    }

    fn vault_may_answer(&self) -> bool {
        self.vault_refused()
            .is_none_or(|refused| refused.elapsed() >= ASK_VAULT_EVERY)
    }

    fn vault_refused(&self) -> MutexGuard<'_, Option<Instant>> {
        self.vault_refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Of one site, or of all sites that have none of their own.
    pub async fn settings(&self, site: Option<SiteId>) -> Result<BackupSettingsView> {
        let mut settings = self.database.backup_settings().await?;
        let own = site.and_then(|site| settings.remove(&Some(site)));
        let is_own = own.is_some();
        let saved = own.or_else(|| settings.remove(&None)).unwrap_or_default();
        let backups = match site {
            Some(site) => self.database.backups(site).await?,
            None => self.database.all_backups().await?,
        };
        let folder = self.folder(&saved);
        Ok(BackupSettingsView {
            is_own,
            free: free_space(&folder).filter(|_| saved.folder.is_none() || folder.is_dir()),
            folder: folder.display().to_string(),
            is_usual_folder: saved.folder.is_none(),
            used: backups
                .iter()
                .filter(|one| is_here(one))
                .map(|one| one.size)
                .sum(),
            settings: saved.settings,
        })
    }

    pub async fn set_settings(&self, site: Option<SiteId>, settings: BackupSettings) -> Result<()> {
        settings.validate().map_err(|problem| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                format!("WPKeep can't use these settings: {problem}."),
            )
        })?;
        self.change_settings(site, |saved| {
            if saved.settings.schedule != settings.schedule {
                saved.scheduled_at = OffsetDateTime::now_utc();
            }
            saved.settings = settings;
        })
        .await
    }

    /// Where new backups go. The ones from before stay where they are.
    pub async fn set_folder(&self, site: Option<SiteId>, folder: Option<PathBuf>) -> Result<()> {
        if let Some(folder) = &folder {
            can_write(folder)?;
        }
        self.change_settings(site, |saved| saved.folder = folder)
            .await
    }

    /// The site then uses the settings for all sites.
    pub async fn share_settings(&self, site: SiteId) -> Result<()> {
        self.database.forget_backup_settings(site).await?;
        self.tell_outcome();
        Ok(())
    }

    async fn change_settings(
        &self,
        site: Option<SiteId>,
        change: impl FnOnce(&mut SavedBackupSettings),
    ) -> Result<()> {
        let mut saved = match site {
            Some(site) => {
                self.connections.site(site)?;
                self.settings_for(site).await?
            }
            None => self.shared_settings().await?,
        };
        change(&mut saved);
        self.database.save_backup_settings(site, saved).await?;
        self.tell_outcome();
        Ok(())
    }

    async fn settings_for(&self, site: SiteId) -> Result<SavedBackupSettings> {
        match self.database.backup_settings().await?.remove(&Some(site)) {
            Some(own) => Ok(own),
            None => self.shared_settings().await,
        }
    }

    async fn shared_settings(&self) -> Result<SavedBackupSettings> {
        let mut settings = self.database.backup_settings().await?;
        Ok(settings.remove(&None).unwrap_or_default())
    }

    fn folder(&self, saved: &SavedBackupSettings) -> PathBuf {
        saved.folder.clone().unwrap_or_else(|| self.folder.clone())
    }

    async fn work(
        &self,
        mut backup: BackupRecord,
        saved: SavedBackupSettings,
        cancel: CancellationToken,
    ) {
        let was_open = !self.connections.open_sessions(backup.site_id).is_empty();
        let turn = self.turn(backup.site_id);
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(WpKeepError::harmless(
                ErrorCode::Cancelled,
                "This was cancelled.",
            )),
            _turn = turn.lock() => self.copy(&mut backup, &saved, &cancel).await,
        };
        backup.ended_at = Some(OffsetDateTime::now_utc());
        match result {
            Ok(done) => {
                backup.state = BackupState::Complete;
                backup.size = done.size;
                backup.contents = done.contents;
                backup.changed_files = done.changed_files;
            }
            Err(error) if error.code == ErrorCode::Cancelled => {
                backup.state = BackupState::Cancelled;
            }
            Err(error) => {
                backup.state = BackupState::Failed;
                backup.problem = Some(error.message);
            }
        }
        tracing::info!(backup = %backup.id, site = %backup.site_id, state = ?backup.state, "backup ended");
        if self.database.save_backup(&backup).await.is_err() {
            // The next start finds it unfinished and removes the file.
            tracing::error!(backup = %backup.id, "the backup could not be added to the history");
        } else if backup.state == BackupState::Complete {
            self.make_room(backup.site_id, saved.settings.keep).await;
        }
        self.running().remove(&backup.id);
        // A night with a hundred sites must not leave a hundred connections.
        if backup.started_by == StartedBy::Schedule && !was_open {
            self.connections.disconnect(backup.site_id);
        }
        self.tell_outcome();
    }

    /// Deletes the oldest backups of a site beyond those that stay.
    async fn make_room(&self, site: SiteId, keep: u32) {
        let Ok(backups) = self.database.backups(site).await else {
            return;
        };
        for old in too_many(&backups, keep) {
            // If it doesn't work now, it does after the next backup.
            if let Err(error) = self.delete(old).await {
                tracing::warn!(backup = %old, code = ?error.code, "an old backup stays");
            }
        }
    }

    async fn copy(
        &self,
        backup: &mut BackupRecord,
        saved: &SavedBackupSettings,
        cancel: &CancellationToken,
    ) -> Result<Done> {
        // Creating it would fill this computer's own disk instead.
        if saved.folder.as_ref().is_some_and(|folder| !folder.is_dir()) {
            return Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "The folder for backups isn't there. Is its disk connected?",
            ));
        }
        let site = backup.site_id;
        self.progress(backup.id, BackupProgress::at(BackupStage::Copying));
        let connection = self.dispatcher.connection(site)?;
        let options = || ExecuteOptions {
            cancel: cancel.clone(),
            ..ExecuteOptions::default()
        };
        let info = connection.execute::<SystemInfo>(NoInput {}, options());
        let version = info.await.result?.wordpress_version;
        let plugins = connection.execute::<PluginsList>(NoInput {}, options());
        backup.plugins = u32::try_from(plugins.await.result?.plugins.len()).ok();
        backup.wordpress_version = Some(version.clone());

        let about = BackupAbout {
            site: backup.site_name.clone(),
            address: self.connections.site(site)?.site.url,
            started_at: backup.started_at,
            wordpress_version: Some(version),
            copied: saved.settings.input(),
        };
        let code = self.credentials.recovery_code().await?.code;
        let file = Arc::new(BackupFile::create(backup.file.clone(), code, about).await?);
        let result = self
            .fill(backup, saved.settings.input(), &file, cancel)
            .await;
        if result.is_err() {
            file.discard().await;
        }
        result
    }

    async fn fill(
        &self,
        backup: &BackupRecord,
        input: SiteBackupInput,
        file: &Arc<BackupFile>,
        cancel: &CancellationToken,
    ) -> Result<Done> {
        let site = backup.site_id;
        let question =
            serde_json::to_value(&input).map_err(|_| refused("This backup can't be described."))?;
        let (seen, mut progress) = tokio::sync::watch::channel(None::<Progress>);
        let options = ExecuteOptions {
            cancel: cancel.clone(),
            // Whoever asked for the backup agreed to copy the site.
            confirmation: Some(self.dispatcher.confirm(site, &SiteBackup::ID, question)?),
            on_progress: Some(Arc::new(move |now| {
                seen.send_replace(Some(now));
            })),
            backup: Some(file.clone()),
            ..ExecuteOptions::default()
        };
        let connection = self.dispatcher.connection(site)?;
        let copying = connection.execute::<SiteBackup>(input, options);
        tokio::pin!(copying);
        let outcome = loop {
            tokio::select! {
                biased;
                outcome = &mut copying => break outcome,
                Ok(()) = progress.changed() => {
                    let now = progress.borrow_and_update().clone();
                    if let Some(Progress { done, total, .. }) = now {
                        self.progress(backup.id, BackupProgress {
                            stage: BackupStage::Copying,
                            done: done.unwrap_or(0),
                            total,
                        });
                    }
                }
            }
        };
        let changed_files = outcome.result?.changed_files;
        let size = file.finish().await?;
        // Only what can be read again from the disk is a backup.
        self.progress(backup.id, BackupProgress::at(BackupStage::Checking));
        let code = self.credentials.recovery_code().await?.code;
        Ok(Done {
            size,
            contents: check_backup(&backup.file, code, cancel.clone()).await?,
            changed_files,
        })
    }

    fn progress(&self, id: BackupId, now: BackupProgress) {
        if let Some(running) = self.running().get_mut(&id) {
            let is_new = running.progress.stage != now.stage;
            running.progress = now;
            if is_new || running.told_at.elapsed() >= TELL_EVERY {
                running.told_at = Instant::now();
                self.tell();
            }
        }
    }

    fn tell(&self) {
        // Nobody may be listening, as in a test.
        let _ = self.changes.send(());
    }

    fn tell_outcome(&self) {
        self.tell();
        let _ = self.outcomes.send(());
    }

    async fn finished(&self, id: BackupId) -> Result<BackupRecord> {
        if self.running().contains_key(&id) {
            return Err(refused("This backup is still running."));
        }
        self.database
            .backup(id)
            .await?
            .ok_or_else(|| refused("This backup is no longer in the history."))
    }

    /// Shared by all sites on the same server.
    fn turn(&self, site: SiteId) -> Arc<tokio::sync::Mutex<()>> {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        servers.entry(self.server(site)).or_default().clone()
    }

    /// The server's name, or something else that no other site shares.
    pub(crate) fn server(&self, site: SiteId) -> String {
        self.connections
            .site(site)
            .ok()
            .and_then(|snapshot| {
                snapshot
                    .profiles
                    .iter()
                    .filter(|profile| profile.enabled && profile.kind == AdapterKind::SSH)
                    .find_map(|profile| SshSettings::read(&profile.settings).ok())
                    .map(|settings| settings.to.server.to_string())
            })
            .unwrap_or_else(|| site.to_string())
    }

    fn running(&self) -> MutexGuard<'_, HashMap<BackupId, Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A name that says which backup it is, also without WPKeep. In a folder for
/// the site.
fn file_name(name: &str, site: SiteId, id: BackupId, at: OffsetDateTime) -> PathBuf {
    let short = |id: String| id.chars().take(8).collect::<String>();
    let at = at
        .format(format_description!(
            "[year]-[month]-[day] [hour][minute] UTC"
        ))
        .unwrap_or_default();
    Path::new(&format!("{} {}", plain_name(name), short(site.to_string())))
        .join(format!("{at} {}.{ENDING}", short(id.to_string())))
}

/// A complete backup whose file is where it was. Its disk may be away.
fn is_here(backup: &BackupRecord) -> bool {
    backup.state == BackupState::Complete && backup.file.is_file()
}

/// Which of a site's backups, the newest first, are more than should stay. The
/// newest of each kind always stays, so that a row of copies of the database
/// never pushes the last copy of the files out.
fn too_many(backups: &[BackupRecord], keep: u32) -> Vec<BackupId> {
    let mut kinds = Vec::new();
    let mut stay = 0;
    backups
        .iter()
        .filter(|backup| is_here(backup) && !backup.is_kept)
        .filter(|backup| {
            let is_newest = !kinds.contains(&backup.scope);
            if is_newest {
                kinds.push(backup.scope);
            }
            stay += 1;
            stay > keep && !is_newest
        })
        .map(|backup| backup.id)
        .collect()
}

/// Finds out now, not in the middle of the night.
fn can_write(folder: &Path) -> Result<()> {
    let trial = folder.join(format!(".wpkeep-{}", BackupId::random()));
    std::fs::File::create_new(&trial)
        .and_then(|_| std::fs::remove_file(&trial))
        .map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "WPKeep can't write in this folder. Choose another one.",
            )
        })
}

/// Every system accepts this as part of a file name.
fn plain_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<_> = name.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(LONGEST_FOLDER_NAME).collect();
    if name.is_empty() {
        "site".to_owned()
    } else {
        name.trim_end().to_owned()
    }
}

fn refused(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}

/// Whether a pattern of what a backup leaves out can mean `place` or something
/// in it. Says yes if in doubt.
fn may_match_in(pattern: &str, place: &str) -> bool {
    let start = pattern.split('*').next().unwrap_or_default();
    let has_star = start.len() < pattern.len();
    let is_in = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    is_in(place, start)
        || is_in(start, place)
        || (has_star && place.starts_with(start))
        || (has_star && start.starts_with(place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_name_becomes_a_safe_folder_name() {
        assert_eq!(plain_name("Bakery: \"best\" ../../etc"), "Bakery best etc");
        assert_eq!(plain_name("Café 日本."), "Café 日本");
        assert_eq!(plain_name("/."), "site");
        assert_eq!(plain_name(&"a ".repeat(100)).len(), 39);
    }
}
