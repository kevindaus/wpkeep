//! Everything behind the commands, without Tauri, so that tests can use it.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use jiff::ZonedDateTime;
use serde_json::Value;
use time::OffsetDateTime;
use tokio::{
    sync::{RwLock, RwLockWriteGuard},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use wpkeep_agent::{AgentClient, AgentRelease, SiteAgents, agent_zip};
use wpkeep_core::{
    connections::{ConnectionManager, HostKeys, OtherSite, Services},
    contracts::{
        Adapter, AdapterKind, BackupId, ConfirmationToken, Connection, ConnectionExt,
        CredentialKind, CredentialVault, ErrorCode, ExecuteOptions, Operation, OperationId,
        Outcome, ProfileId, ProgressListener, Result, RunContext, RunId, RunStore, SecretBytes,
        ServerAddress, SiteId, VaultStatus, WpKeepError,
    },
    operations::{
        CronStatus, Dispatcher, FilePath, FileSaved, FilesDownload, FilesUpload, FilesUploadInput,
        PluginsList, Registry, SiteCheck, SystemInfo, ThemesList,
    },
};
use wpkeep_infra::{
    ClaudeAccess, ClaudeAsked, Database, EncryptedCredentials, OldFilesStore, OsVault,
    PassphraseVault, SavedAnswer, StartedBy,
};

use wpkeep_sftp::find_sites as find_sites_over_sftp;
use wpkeep_ssh::{Destination, FoundFolder, find_sites as find_sites_over_ssh, unlock_key};

use crate::{
    backups::Backups,
    cron::Cron,
    download::Download,
    health::Health,
    outside::Visitor,
    update_runs::UpdateRuns,
    upload::Upload,
    uptime::{Pace, Uptime},
    views::{CronView, HostKeyView, OtherSiteView, SoftwareView, UpdateItem, VaultView},
};

const LOOK_AT_SCHEDULE_EVERY: Duration = Duration::from_secs(60);
const LOOK_FOR_TASKS_EVERY: Duration = Duration::from_secs(15);
const TIDY_OLD_FILES_EVERY: Duration = Duration::from_secs(60 * 60);
/// Includes logging in.
const LOOK_FOR_SITES: Duration = Duration::from_secs(60);
/// Larger than any private key.
const LARGEST_KEY_FILE: u64 = 64 * 1024;

/// The running app: its data, its sites and their connections.
pub struct Backend {
    pub connections: Arc<ConnectionManager>,
    pub backups: Arc<Backups>,
    /// Nothing if this computer can't make secure connections to websites.
    agents: Option<SiteAgents>,
    pub uptime: Arc<Uptime>,
    pub updates: Arc<UpdateRuns>,
    pub cron: Arc<Cron>,
    pub health: Health,
    host_keys: Arc<HostKeys>,
    credentials: Arc<EncryptedCredentials>,
    dispatcher: Arc<Dispatcher>,
    database: Database,
    pub old_files: OldFilesStore,
    vault: Arc<dyn CredentialVault>,
    /// Set when the passphrase vault is in use.
    passphrase: Option<Arc<PassphraseVault>>,
    running: Mutex<HashMap<String, CancellationToken>>,
    /// Shared by the operations that run, and taken whole by an update.
    activity: RwLock<()>,
    /// Held until the app closes. See [`only_copy`].
    lock: File,
}

/// The connections this build offers.
#[must_use]
pub fn adapters(host_keys: &Arc<HostKeys>) -> Vec<Arc<dyn Adapter>> {
    #[cfg(feature = "fake-adapters")]
    {
        use serde_json::json;
        use wpkeep_core::{
            contracts::BackupPart,
            operations::{SiteBackup, SiteHealth, SiteRestore},
        };
        use wpkeep_testkit::FakeAdapter;

        let _ = host_keys;
        let fake = |kind| {
            let info = json!({
                "wordpress_version": "7.0",
                "wordpress_update": "7.0.1",
                "php_version": "8.4.1",
                "php_source": "website",
                "multisite": false
            });
            let plugins = json!({ "plugins": [{
                "file": "akismet/akismet.php",
                "name": "Akismet",
                "version": "5.6",
                "active": true,
                "update": null
            }] });
            let themes = json!({ "themes": [{
                "folder": "astra",
                "name": "Astra",
                "version": "4.8",
                "state": "active",
                "update": null
            }] });
            Arc::new(
                FakeAdapter::new(
                    kind,
                    [
                        (SystemInfo::ID, info),
                        (PluginsList::ID, plugins),
                        (ThemesList::ID, themes),
                        (SiteCheck::ID, json!({ "problem": null })),
                        (
                            CronStatus::ID,
                            json!({
                                "disabled": true,
                                "address": null,
                                "scheduled": 9,
                                "overdue": 1,
                                "overdue_tasks": [{
                                    "hook": "publish_future_post",
                                    "due_at": "2026-12-30T09:00:00Z"
                                }],
                                "next_at": null
                            }),
                        ),
                        (
                            SiteHealth::ID,
                            json!({
                                "errors_shown": true,
                                "error_log": "off",
                                "registration": { "state": "closed" },
                                "home": "https://example.com",
                                "address": "https://example.com",
                                "hidden_from_search": true
                            }),
                        ),
                        (SiteBackup::ID, json!({ "changed_files": 0 })),
                        (SiteRestore::ID, json!({})),
                    ],
                )
                .with_password("demo")
                .with_backup([(BackupPart::Database, b"-- A pretend database\n".to_vec())]),
            )
        };
        vec![fake(AdapterKind::SSH)]
    }
    #[cfg(not(feature = "fake-adapters"))]
    {
        let ssh = wpkeep_ssh::SshAdapter::new(host_keys.clone());
        let sftp = wpkeep_sftp::SftpAdapter::new(host_keys.clone());
        let mut adapters: Vec<Arc<dyn Adapter>> = vec![Arc::new(ssh), Arc::new(sftp)];
        if let Some(client) = agent_client() {
            adapters.push(Arc::new(wpkeep_agent::AgentAdapter::new(client)));
        }
        adapters
    }
}

fn agent_client() -> Option<AgentClient> {
    AgentClient::new()
        .inspect_err(|error| tracing::error!(code = ?error.code, "agents can't be used"))
        .ok()
}

impl Backend {
    /// Opens the data in `folder` and starts connecting.
    pub async fn open(
        folder: &Path,
        adapters: impl FnOnce(&Arc<HostKeys>) -> Vec<Arc<dyn Adapter>>,
    ) -> Result<Self> {
        fs::create_dir_all(folder).map_err(|_| no_folder())?;
        let lock = only_copy(folder)?;
        // The app can work without a log, but not without its data.
        let _ = wpkeep_infra::logging::start(&folder.join("logs"));
        let database = Database::open(&database_file(folder))?;
        wpkeep_infra::remove_old_backup(&database_file(folder));

        let passphrase = Arc::new(PassphraseVault::new(database.clone()));
        let system = Arc::new(OsVault::default());
        // Once a passphrase protects some keys, it must stay in use.
        let use_passphrase = passphrase.is_set_up().await?
            || (cfg!(target_os = "linux") && system.status().await == VaultStatus::Absent);
        if use_passphrase {
            Self::with_vault(
                folder,
                lock,
                database,
                passphrase.clone(),
                Some(passphrase),
                adapters,
            )
            .await
        } else {
            Self::with_vault(folder, lock, database, system, None, adapters).await
        }
    }

    /// Like [`Self::open`], with a vault chosen by the caller.
    pub async fn open_with_vault(
        folder: &Path,
        vault: Arc<dyn CredentialVault>,
        adapters: impl FnOnce(&Arc<HostKeys>) -> Vec<Arc<dyn Adapter>>,
    ) -> Result<Self> {
        let lock = only_copy(folder)?;
        let database = Database::open(&database_file(folder))?;
        Self::with_vault(folder, lock, database, vault, None, adapters).await
    }

    async fn with_vault(
        folder: &Path,
        lock: File,
        database: Database,
        vault: Arc<dyn CredentialVault>,
        passphrase: Option<Arc<PassphraseVault>>,
        adapters: impl FnOnce(&Arc<HostKeys>) -> Vec<Arc<dyn Adapter>>,
    ) -> Result<Self> {
        database.mark_interrupted_runs().await?;
        let host_keys = Arc::new(HostKeys::new(Arc::new(database.clone())));
        let credentials = Arc::new(EncryptedCredentials::new(database.clone(), vault.clone()));
        let connections = Arc::new(
            ConnectionManager::load(Services {
                store: Arc::new(database.clone()),
                credentials: credentials.clone(),
                authentication: credentials.clone(),
                adapters: adapters(&host_keys),
            })
            .await?,
        );
        let agents = agent_client().map(|client| {
            SiteAgents::new(
                client,
                connections.clone(),
                credentials.clone(),
                credentials.clone(),
                AgentRelease::shipped()
                    .inspect_err(|error| tracing::warn!(%error, "agents can't be updated"))
                    .ok(),
            )
        });
        let registry = Registry::standard().map_err(|error| {
            tracing::error!(%error, "an operation is defined wrongly");
            WpKeepError::harmless(ErrorCode::Unsupported, "This copy of WPKeep is faulty.")
        })?;
        let dispatcher = Arc::new(Dispatcher::new(
            connections.clone(),
            registry,
            Arc::new(database.clone()),
        ));
        let backups = Backups::open(
            folder,
            dispatcher.clone(),
            connections.clone(),
            database.clone(),
            credentials.clone(),
        );
        let old_files = OldFilesStore::open(
            folder.join("old-files"),
            database.clone(),
            credentials.clone(),
        );
        let cron = Cron::new(connections.clone(), dispatcher.clone(), database.clone());
        for saved in database.saved_answers().await? {
            if saved.operation == CronStatus::ID
                && let Ok(status) = serde_json::from_value(saved.answer)
            {
                cron.learn(saved.site, &status);
            }
        }
        let backups = Arc::new(backups.await?);
        let uptime = Arc::new(Uptime::new(connections.clone(), Pace::default()));
        let updates = UpdateRuns::open(
            dispatcher.clone(),
            connections.clone(),
            backups.clone(),
            uptime.clone(),
            database.clone(),
        );
        Ok(Self {
            credentials,
            old_files: old_files.await,
            updates: Arc::new(updates.await?),
            backups,
            uptime,
            cron: Arc::new(cron),
            health: Health::new(
                connections.clone(),
                dispatcher.clone(),
                database.clone(),
                Visitor::default(),
            ),
            dispatcher,
            database,
            connections,
            agents,
            host_keys,
            vault,
            passphrase,
            running: Mutex::default(),
            activity: RwLock::default(),
            lock,
        })
    }

    pub async fn vault_status(&self) -> Result<VaultView> {
        let status = self.vault.status().await;
        Ok(match (&self.passphrase, status) {
            (_, VaultStatus::Ready) => VaultView::Ready,
            (Some(vault), _) if vault.is_set_up().await? => VaultView::EnterPassphrase,
            (Some(_), _) => VaultView::ChoosePassphrase,
            (None, VaultStatus::Locked) => VaultView::Locked,
            (None, VaultStatus::Absent) => VaultView::Absent,
        })
    }

    /// Enters or chooses the passphrase. For a system vault, which the user
    /// unlocks elsewhere, it only tries the connections again.
    pub async fn unlock_vault(&self, passphrase: SecretBytes) -> Result<()> {
        if let Some(vault) = &self.passphrase {
            vault.unlock(passphrase).await?;
        }
        self.backups.vault_unlocked();
        self.connections.vault_unlocked();
        Ok(())
    }

    /// The server key that waits for the user's decision, if any.
    pub async fn offered_host_key(&self, profile: ProfileId) -> Result<Option<HostKeyView>> {
        let server = self.server(profile)?;
        let Some(offered) = self.host_keys.waiting(&server) else {
            return Ok(None);
        };
        let known = self.host_keys.trusted(&server).await?;
        Ok(Some(HostKeyView {
            server: server.to_string(),
            algorithm: offered.algorithm,
            fingerprint: offered.fingerprint,
            known_fingerprint: known.map(|key| key.fingerprint),
        }))
    }

    /// Trusts the server key with the fingerprint that the user saw.
    pub async fn accept_host_key(&self, profile: ProfileId, fingerprint: &str) -> Result<()> {
        let server = self.server(profile)?;
        self.host_keys.accept(&server, fingerprint).await?;
        self.connections.server_accepted();
        Ok(())
    }

    #[must_use]
    pub fn other_site(&self, profile: ProfileId) -> Option<OtherSiteView> {
        let OtherSite {
            finding,
            known,
            found,
        } = self.connections.other_site(profile)?;
        Some(OtherSiteView {
            finding,
            known_address: known.home_url,
            found_address: found.home_url,
        })
    }

    /// The user agreed that this is the site. Its agent has to know it too.
    pub async fn accept_other_site(&self, profile: ProfileId, finding: Uuid) -> Result<()> {
        let found = self
            .connections
            .other_site(profile)
            .filter(|other| other.finding == finding)
            .map(|other| other.found);
        let used = self.connections.profile(profile)?;
        let is_agent = used.kind == AdapterKind::AGENT;
        if let (true, Some(agents), Some(found)) = (is_agent, &self.agents, &found) {
            agents.accept_site(profile, found).await?;
        }
        self.connections.accept_other_site(profile, finding).await?;
        if let (false, Some(agents), Some(found)) = (is_agent, &self.agents, &found) {
            agents.accept_too(used.site_id, found).await;
        }
        Ok(())
    }

    /// Adds and removes the agents of sites.
    pub fn agents(&self) -> Result<&SiteAgents> {
        self.agents.as_ref().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This computer can't use WPKeep's agent. The log says why.",
            )
        })
    }

    /// Makes a new agent for a site, and saves it as a ZIP file.
    pub async fn save_agent(&self, site: SiteId, address: &str, target: &Path) -> Result<()> {
        let bundle = self.agents()?.make(site, address).await?;
        fs::write(target, agent_zip(&bundle)?).map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::FilesystemError,
                "WPKeep can't save the file there. Choose another folder.",
            )
        })
    }

    /// Connects again from the beginning.
    pub async fn test_profile(&self, profile: ProfileId) -> Result<()> {
        let site = self.connections.profile(profile)?.site_id;
        let _using = match &self.agents {
            Some(agents) => Some(agents.ready(site).await),
            None => None,
        };
        self.connections.test_profile(profile).await
    }

    /// Saves a private key for an SSH or SFTP connection. The file stays as it is, and
    /// the passphrase isn't kept.
    pub async fn import_key(
        &self,
        profile: ProfileId,
        file: &Path,
        passphrase: Option<SecretBytes>,
    ) -> Result<()> {
        self.server(profile)?;
        let key = unlock_key(&read_key_file(file)?, passphrase.as_ref())?;
        self.connections
            .set_credential(profile, CredentialKind::SshPrivateKey, key)
            .await
    }

    /// Logs in with the password once, and sets up WPKeep's own key for later.
    pub async fn set_up_key(&self, profile: ProfileId, password: SecretBytes) -> Result<()> {
        self.server(profile)?;
        if password.expose().is_empty() {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "Enter the password.",
            ));
        }
        self.connections.set_up_key(profile, password).await
    }

    fn server(&self, profile: ProfileId) -> Result<ServerAddress> {
        let profile = self.connections.profile(profile)?;
        if ![AdapterKind::SSH, AdapterKind::SFTP].contains(&profile.kind) {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This isn't an SSH or SFTP connection.",
            ));
        }
        Ok(Destination::read(&profile.settings)?.server)
    }

    /// Looks for WordPress on the server of an SSH or SFTP connection, so that
    /// the user can choose the site's folder.
    pub async fn find_sites(&self, profile: ProfileId) -> Result<Vec<FoundFolder>> {
        let profile = self.connections.profile(profile)?;
        let context = RunContext::new(RunId::random(), Instant::now() + LOOK_FOR_SITES);
        let login = self.credentials.as_ref();
        if profile.kind == AdapterKind::SSH {
            find_sites_over_ssh(&profile, login, &self.host_keys, &context).await
        } else {
            find_sites_over_sftp(&profile, login, &self.host_keys, &context).await
        }
    }

    /// Adds SFTP to a site with the server, folder and login of its SSH
    /// connection. The two don't depend on each other after that.
    pub async fn add_sftp_like_ssh(&self, site: SiteId) -> Result<ProfileId> {
        let ssh = self
            .connections
            .site(site)?
            .profiles
            .into_iter()
            .find(|profile| profile.kind == AdapterKind::SSH)
            .ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "This site has no SSH connection to copy.",
                )
            })?;
        let mut settings = ssh.settings;
        settings.remove("wp_cli");
        let added = self
            .connections
            .add_with_same_login(ssh.id, AdapterKind::SFTP, settings)
            .await?;
        Ok(added.id)
    }

    /// Runs an operation. `request` is the caller's own name for it, for use
    /// with [`Self::cancel`].
    pub async fn run(
        &self,
        request: String,
        site: SiteId,
        operation: OperationId,
        input: Value,
        confirmation: Option<ConfirmationToken>,
    ) -> Result<Outcome<Value>> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        let _using = match &self.agents {
            Some(agents) => Some(agents.ready(site).await),
            None => None,
        };
        let connection = self.dispatcher.connection(site)?;
        let options = ExecuteOptions {
            confirmation,
            history: Some(self.old_files.of(site)),
            ..ExecuteOptions::default()
        };
        self.running()
            .insert(request.clone(), options.cancel.clone());
        let outcome = connection.execute_raw(&operation, input, options).await;
        self.running().remove(&request);
        if operation == CronStatus::ID
            && let Ok(answer) = &outcome.result
            && let Ok(status) = serde_json::from_value(answer.clone())
        {
            self.cron.learn(site, &status);
            if self.health.learn(site, status).await.is_err() {
                tracing::warn!("the late tasks could not be kept");
            }
        }
        if let (true, Ok(answer)) = (is_kept(&operation), &outcome.result) {
            let saved = SavedAnswer {
                site,
                operation,
                answer: answer.clone(),
                read_at: OffsetDateTime::now_utc(),
            };
            // The caller has the answer, so only searching suffers.
            if self.database.save_answer(saved).await.is_err() {
                tracing::warn!("an answer could not be kept");
            }
        }
        Ok(outcome)
    }

    /// Checks the health of a site. See [`Health::check`]. `request` is for
    /// [`Self::cancel`].
    pub async fn check_health(&self, request: String, site: SiteId) -> Result<()> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        let _using = match &self.agents {
            Some(agents) => Some(agents.ready(site).await),
            None => None,
        };
        let cancel = CancellationToken::new();
        self.running().insert(request.clone(), cancel.clone());
        let result = self.health.check(site, &cancel).await;
        self.running().remove(&request);
        result
    }

    /// Notes that the user agreed to exactly this change. See
    /// [`Dispatcher::confirm`].
    pub fn confirm(
        &self,
        site: SiteId,
        operation: &OperationId,
        input: Value,
    ) -> Result<ConfirmationToken> {
        self.dispatcher.confirm(site, operation, input)
    }

    /// The plugins and themes that each site had when it was last read.
    pub async fn software(&self) -> Result<Vec<SoftwareView>> {
        let mut sites = HashMap::<SiteId, SoftwareView>::new();
        for saved in self.database.saved_answers().await? {
            if !is_kept(&saved.operation) || saved.operation == CronStatus::ID {
                continue;
            }
            sites
                .entry(saved.site)
                .or_insert_with(|| SoftwareView::new(saved.site, saved.read_at))
                .add(saved);
        }
        Ok(sites.into_values().collect())
    }

    /// What the user lets Claude see.
    pub async fn claude_access(&self) -> Result<ClaudeAccess> {
        self.database.claude_access().await
    }

    pub async fn save_claude_access(&self, access: ClaudeAccess) -> Result<()> {
        self.database.save_claude_access(access).await
    }

    pub async fn claude_asked(&self) -> Result<Vec<ClaudeAsked>> {
        self.database.claude_asked().await
    }

    pub async fn save_claude_asked(&self, asked: ClaudeAsked) -> Result<i64> {
        self.database.save_claude_asked(asked).await
    }

    pub async fn save_claude_outcome(&self, id: i64, outcome: String) -> Result<()> {
        self.database.save_claude_outcome(id, outcome).await
    }

    /// Starts a backup and returns at once. See [`Backups::start`].
    pub async fn start_backup(&self, site: SiteId, by: StartedBy) -> Result<BackupId> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        self.backups.start(site, by).await
    }

    /// Starts updates and returns at once. See [`UpdateRuns::start`].
    pub fn start_updates(&self, site: SiteId, items: Vec<UpdateItem>) -> Result<()> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        self.updates.start(site, items)
    }

    /// Starts a restore and returns at once. See [`Backups::restore`].
    pub async fn restore_backup(&self, backup: BackupId, name: &str) -> Result<()> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        self.backups.restore(backup, name).await
    }

    /// Lets a site run its overdue tasks. See [`Cron::run`].
    pub async fn run_cron(
        &self,
        site: SiteId,
        confirmation: Option<ConfirmationToken>,
    ) -> Result<CronView> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        self.cron.run(site, confirmation.as_ref()).await
    }

    /// Has sites run their overdue tasks for as long as the app runs.
    pub async fn keep_running_tasks(self: Arc<Self>) {
        loop {
            // An app update waits for nothing new to start.
            if let Ok(_active) = self.activity.try_read()
                && let Err(error) = self.cron.start_due().await
            {
                tracing::warn!(code = ?error.code, "scheduled tasks could not be started");
            }
            tokio::time::sleep(LOOK_FOR_TASKS_EVERY).await;
        }
    }

    /// Starts scheduled backups and updates for as long as the app runs. One
    /// that was missed, because it didn't run, starts now.
    pub async fn keep_to_the_schedule(self: Arc<Self>) {
        let mut backup_ended = self.backups.outcomes();
        let mut updates_ended = self.updates.outcomes();
        let mut tidied = Instant::now();
        loop {
            // An app update waits for nothing new to start.
            if let Ok(_active) = self.activity.try_read() {
                let now = ZonedDateTime::now();
                // A site that needs both is backed up first.
                if let Err(error) = self.backups.start_due(&now).await {
                    tracing::warn!(code = ?error.code, "scheduled backups could not start");
                }
                if let Err(error) = self.updates.start_due(&now).await {
                    tracing::warn!(code = ?error.code, "scheduled updates could not start");
                }
            }
            if tidied.elapsed() >= TIDY_OLD_FILES_EVERY {
                self.old_files.remove_old().await;
                tidied = Instant::now();
            }
            tokio::select! {
                () = tokio::time::sleep(LOOK_AT_SCHEDULE_EVERY) => {}
                _ = backup_ended.recv() => {}
                _ = updates_ended.recv() => {}
            }
        }
    }

    /// Writes a backup as a normal ZIP file. `request` is for
    /// [`Self::cancel`].
    pub async fn save_backup_as_zip(
        &self,
        request: String,
        file: &Path,
        code: Option<&str>,
        target: &Path,
    ) -> Result<()> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        let cancel = CancellationToken::new();
        self.running().insert(request.clone(), cancel.clone());
        let result = self.backups.save_as_zip(file, code, target, cancel).await;
        self.running().remove(&request);
        result
    }

    /// Copies one file of a site to this computer. `request` is for
    /// [`Self::cancel`].
    pub async fn download_file(
        &self,
        request: String,
        site: SiteId,
        path: String,
        target: &Path,
        on_progress: ProgressListener,
    ) -> Result<()> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        let connection = self.dispatcher.connection(site)?;
        let file = Arc::new(Download::to(target)?);
        let options = ExecuteOptions {
            download: Some(file.clone()),
            on_progress: Some(on_progress),
            ..ExecuteOptions::default()
        };
        self.running()
            .insert(request.clone(), options.cancel.clone());
        let outcome = connection
            .execute::<FilesDownload>(FilePath { path }, options)
            .await;
        self.running().remove(&request);
        outcome.result?;
        file.finish()
    }

    /// Copies one file of this computer to a site. `request` is for
    /// [`Self::cancel`].
    pub async fn upload_file(
        &self,
        request: String,
        site: SiteId,
        input: FilesUploadInput,
        file: &Path,
        confirmation: Option<ConfirmationToken>,
        on_progress: ProgressListener,
    ) -> Result<FileSaved> {
        let _active = self.activity.try_read().map_err(|_| is_updating())?;
        let connection = self.dispatcher.connection(site)?;
        let options = ExecuteOptions {
            confirmation,
            on_progress: Some(on_progress),
            upload: Some(Arc::new(Upload::from(file)?)),
            history: Some(self.old_files.of(site)),
            ..ExecuteOptions::default()
        };
        self.running()
            .insert(request.clone(), options.cancel.clone());
        let outcome = connection.execute::<FilesUpload>(input, options).await;
        self.running().remove(&request);
        outcome.result
    }

    /// Removes a site from WPKeep. The site itself stays as it is.
    pub async fn remove_site(&self, site: SiteId) -> Result<()> {
        self.connections.remove_site(site).await?;
        self.old_files.remove_old().await;
        Ok(())
    }

    /// Does nothing when the operation has already finished.
    pub fn cancel(&self, request: &str) {
        if let Some(cancel) = self.running().get(request) {
            cancel.cancel();
        }
    }

    /// Refuses new operations and waits for the running ones to end. Work can
    /// start again once the returned guard is dropped.
    pub async fn wait_until_idle(&self) -> RwLockWriteGuard<'_, ()> {
        self.activity.write().await
    }

    /// Lets the next copy of the app start before this one has fully closed.
    pub fn make_way(&self) {
        let _ = self.lock.unlock();
    }

    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn is_updating() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::UpdateFailed,
        "WPKeep is about to restart for an update. Try again after that.",
    )
}

fn is_kept(operation: &OperationId) -> bool {
    [
        SystemInfo::ID,
        PluginsList::ID,
        ThemesList::ID,
        SiteCheck::ID,
        CronStatus::ID,
    ]
    .contains(operation)
}

fn read_key_file(path: &Path) -> Result<SecretBytes> {
    let unreadable =
        |_| WpKeepError::harmless(ErrorCode::InvalidInput, "WPKeep can't read this file.");
    let file = File::open(path).map_err(unreadable)?;
    // Reserved at once, because growing would leave copies in memory.
    let mut bytes = Vec::with_capacity(LARGEST_KEY_FILE as usize + 2);
    file.take(LARGEST_KEY_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    Ok(SecretBytes::new(bytes))
}

/// The file in `folder` that holds everything the user saved.
#[must_use]
pub fn database_file(folder: &Path) -> PathBuf {
    folder.join("wpkeep.db")
}

/// Two copies of the app would not know about each other's operations, and
/// could change the same site at once.
pub(crate) fn only_copy(folder: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("wpkeep.lock"))
        .map_err(|_| no_folder())?;
    file.try_lock().map_err(|_| {
        WpKeepError::harmless(
            ErrorCode::StorageFailed,
            "WPKeep is already open. Use the window that is open, or close it first.",
        )
    })?;
    Ok(file)
}

fn no_folder() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep can't use its data folder on this computer.",
    )
}
