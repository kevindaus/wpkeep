//! Makes backups of sites and looks after their history. ADR 21 has the rules.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use time::{OffsetDateTime, macros::format_description};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    connections::ConnectionManager,
    contracts::{
        AdapterKind, BackupId, ConnectionExt, ErrorCode, ExecuteOptions, Operation, Progress,
        Result, SiteId, WpKeepError,
    },
    operations::{
        BackupScope, Dispatcher, NoInput, PluginsList, SiteBackup, SiteBackupInput, SystemInfo,
    },
};
use wpkeep_infra::{
    BackupAbout, BackupContents, BackupFile, BackupRecord, BackupState, Database,
    EncryptedCredentials, RecoveryCode, StartedBy, about_backup, check_backup, not_a_code,
    remove_backup_file, save_backup_as_zip,
};
use wpkeep_ssh::SshSettings;

use crate::views::{BackupProgress, BackupStage, BackupView, RecoveryCodeView};

const FOLDER: &str = "backups";
const ENDING: &str = "wpkeep-backup";
const LONGEST_FOLDER_NAME: usize = 40;
/// How often the window hears about progress.
const TELL_EVERY: Duration = Duration::from_millis(400);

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
}

struct Running {
    site: SiteId,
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
        })
    }

    /// Says that the history or the progress of any backup changed.
    #[must_use]
    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.running().is_empty()
    }

    /// Starts a backup and returns at once. The history shows how it goes.
    pub async fn start(self: &Arc<Self>, site: SiteId, by: StartedBy) -> Result<BackupId> {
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
            scope: BackupScope::Content,
            state: BackupState::Running,
            problem: None,
            started_at,
            ended_at: None,
            file: self.file_for(&snapshot.site.name, site, id, started_at),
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
        tokio::spawn(async move { backups.work(backup, cancel).await });
        Ok(id)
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
        remove_backup_file(&backup.file)?;
        if let Some(folder) = backup.file.parent() {
            // Only works when it is empty, which is the point.
            let _ = std::fs::remove_dir(folder);
        }
        self.database.forget_backup(id).await?;
        self.tell();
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

    async fn work(&self, mut backup: BackupRecord, cancel: CancellationToken) {
        let turn = self.turn(backup.site_id);
        let result = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(WpKeepError::harmless(
                ErrorCode::Cancelled,
                "This was cancelled.",
            )),
            _turn = turn.lock() => self.copy(&mut backup, &cancel).await,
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
        }
        self.running().remove(&backup.id);
        self.tell();
    }

    async fn copy(&self, backup: &mut BackupRecord, cancel: &CancellationToken) -> Result<Done> {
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
        };
        let code = self.credentials.recovery_code().await?.code;
        let file = Arc::new(BackupFile::create(backup.file.clone(), code, about).await?);
        let result = self.fill(backup, &file, cancel).await;
        if result.is_err() {
            file.discard().await;
        }
        result
    }

    async fn fill(
        &self,
        backup: &BackupRecord,
        file: &Arc<BackupFile>,
        cancel: &CancellationToken,
    ) -> Result<Done> {
        let site = backup.site_id;
        let input = SiteBackupInput::usual(backup.scope);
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
        let server = self.connections.site(site).ok().and_then(|snapshot| {
            snapshot
                .profiles
                .iter()
                .filter(|profile| profile.enabled && profile.kind == AdapterKind::SSH)
                .find_map(|profile| SshSettings::read(&profile.settings).ok())
                .map(|settings| settings.server.to_string())
        });
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        servers
            .entry(server.unwrap_or_else(|| site.to_string()))
            .or_default()
            .clone()
    }

    /// A name that says which backup it is, also without WPKeep.
    fn file_for(&self, name: &str, site: SiteId, id: BackupId, at: OffsetDateTime) -> PathBuf {
        let short = |id: String| id.chars().take(8).collect::<String>();
        let at = at
            .format(format_description!(
                "[year]-[month]-[day] [hour][minute] UTC"
            ))
            .unwrap_or_default();
        self.folder
            .join(format!("{} {}", plain_name(name), short(site.to_string())))
            .join(format!("{at} {}.{ENDING}", short(id.to_string())))
    }

    fn running(&self) -> MutexGuard<'_, HashMap<BackupId, Running>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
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
