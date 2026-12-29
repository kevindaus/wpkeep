//! Everything behind the commands, without Tauri, so that tests can use it.

use std::{
    collections::HashMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use serde_json::Value;
use tokio::sync::{RwLock, RwLockWriteGuard};
use tokio_util::sync::CancellationToken;
use wpkeep_core::{
    connections::{ConnectionManager, Services},
    contracts::{
        Adapter, Connection, CredentialVault, ErrorCode, ExecuteOptions, OperationId, Outcome,
        Result, RunStore, SecretBytes, SiteId, VaultStatus, WpKeepError,
    },
    operations::{Dispatcher, Registry},
};
use wpkeep_infra::{Database, EncryptedCredentials, OsVault, PassphraseVault};

use crate::views::VaultView;

/// The running app: its data, its sites and their connections.
pub struct Backend {
    pub connections: Arc<ConnectionManager>,
    dispatcher: Arc<Dispatcher>,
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
pub fn adapters() -> Vec<Arc<dyn Adapter>> {
    #[cfg(feature = "fake-adapters")]
    {
        use serde_json::json;
        use wpkeep_core::{
            contracts::{AdapterKind, Operation},
            operations::{PluginsList, SystemInfo},
        };
        use wpkeep_testkit::FakeAdapter;

        let fake = |kind| {
            let info = json!({
                "wordpress_version": "7.0",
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
            Arc::new(
                FakeAdapter::new(kind, [(SystemInfo::ID, info), (PluginsList::ID, plugins)])
                    .with_password("demo"),
            )
        };
        vec![fake(AdapterKind::SSH), fake(AdapterKind::AGENT)]
    }
    #[cfg(not(feature = "fake-adapters"))]
    Vec::new()
}

impl Backend {
    /// Opens the data in `folder` and starts connecting.
    pub async fn open(folder: &Path, adapters: Vec<Arc<dyn Adapter>>) -> Result<Self> {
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
                lock,
                database,
                passphrase.clone(),
                Some(passphrase),
                adapters,
            )
            .await
        } else {
            Self::with_vault(lock, database, system, None, adapters).await
        }
    }

    /// Like [`Self::open`], with a vault chosen by the caller.
    pub async fn open_with_vault(
        folder: &Path,
        vault: Arc<dyn CredentialVault>,
        adapters: Vec<Arc<dyn Adapter>>,
    ) -> Result<Self> {
        let lock = only_copy(folder)?;
        let database = Database::open(&database_file(folder))?;
        Self::with_vault(lock, database, vault, None, adapters).await
    }

    async fn with_vault(
        lock: File,
        database: Database,
        vault: Arc<dyn CredentialVault>,
        passphrase: Option<Arc<PassphraseVault>>,
        adapters: Vec<Arc<dyn Adapter>>,
    ) -> Result<Self> {
        database.mark_interrupted_runs().await?;
        let credentials = Arc::new(EncryptedCredentials::new(database.clone(), vault.clone()));
        let connections = Arc::new(
            ConnectionManager::load(Services {
                store: Arc::new(database.clone()),
                credentials: credentials.clone(),
                authentication: credentials,
                adapters,
            })
            .await?,
        );
        let registry = Registry::standard().map_err(|error| {
            tracing::error!(%error, "an operation is defined wrongly");
            WpKeepError::harmless(ErrorCode::Unsupported, "This copy of WPKeep is faulty.")
        })?;
        connections.connect_all();
        Ok(Self {
            dispatcher: Arc::new(Dispatcher::new(
                connections.clone(),
                registry,
                Arc::new(database),
            )),
            connections,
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
        self.connections.vault_unlocked();
        Ok(())
    }

    /// Runs an operation. `request` is the caller's own name for it, for use
    /// with [`Self::cancel`].
    pub async fn run(
        &self,
        request: String,
        site: SiteId,
        operation: OperationId,
        input: Value,
    ) -> Result<Outcome<Value>> {
        let _active = self.activity.try_read().map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::UpdateFailed,
                "WPKeep is about to restart for an update. Try again after that.",
            )
        })?;
        let connection = self.dispatcher.connection(site)?;
        let options = ExecuteOptions::default();
        self.running()
            .insert(request.clone(), options.cancel.clone());
        let outcome = connection.execute_raw(&operation, input, options).await;
        self.running().remove(&request);
        Ok(outcome)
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
