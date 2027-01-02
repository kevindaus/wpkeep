use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use async_trait::async_trait;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use time::OffsetDateTime;
use tokio::sync::OnceCell;
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Adapter, AdapterKind, AdapterSession, AgentInstaller, Authentication, CapabilityId,
        CapabilityReport, CapabilityState, ConnectionProfile, ErrorCode, InstallationIdentity,
        KeySetup, Operation, OperationId, Result, RunContext, SecretBytes, WpKeepError,
    },
    operations::{
        CronRun, CronStatus, PluginsActivate, PluginsActivateInput, PluginsDeactivate,
        PluginsDeactivateInput, PluginsList, PluginsPutBack, PluginsUpdate, SiteBackup, SiteCheck,
        SiteHealth, SiteRestore, SystemInfo, ThemesActivate, ThemesList, ThemesPutBack,
        ThemesUpdate, WordpressUpdate,
    },
};

use crate::{
    SshConnection, SshSettings,
    agent::SshInstaller,
    changes::{Kind, Switch},
    find::Place,
    keys::new_key,
    setup::set_up_key,
    wordpress::Site,
};

const NOT_POSSIBLE: &str = "WPKeep can't do this over SSH.";

/// Works on WordPress sites with WP-CLI over SSH.
pub struct SshAdapter {
    host_keys: Arc<HostKeys>,
    handles: BTreeSet<OperationId>,
}

impl SshAdapter {
    #[must_use]
    pub fn new(host_keys: Arc<HostKeys>) -> Self {
        Self {
            host_keys,
            handles: BTreeSet::from([
                SystemInfo::ID,
                PluginsList::ID,
                ThemesList::ID,
                SiteCheck::ID,
                CronStatus::ID,
                CronRun::ID,
                SiteHealth::ID,
                SiteBackup::ID,
                SiteRestore::ID,
                PluginsActivate::ID,
                PluginsDeactivate::ID,
                ThemesActivate::ID,
                PluginsUpdate::ID,
                ThemesUpdate::ID,
                WordpressUpdate::ID,
                PluginsPutBack::ID,
                ThemesPutBack::ID,
            ]),
        }
    }
}

#[async_trait]
impl Adapter for SshAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::SSH
    }

    fn handles(&self) -> &BTreeSet<OperationId> {
        &self.handles
    }

    fn check_settings(&self, settings: &BTreeMap<String, String>) -> Result<()> {
        SshSettings::read(settings).map(|_| ())
    }

    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        let settings = SshSettings::read(&profile.settings)?;
        let connection =
            SshConnection::open(profile, authentication.as_ref(), &self.host_keys, context).await?;
        Ok(self.session(connection, settings))
    }

    fn new_key(&self) -> Result<SecretBytes> {
        new_key()
    }

    async fn open_with_new_key(
        &self,
        profile: &ConnectionProfile,
        setup: KeySetup,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        let settings = SshSettings::read(&profile.settings)?;
        let connection = set_up_key(&settings, setup, &self.host_keys, context).await?;
        Ok(self.session(connection, settings))
    }
}

impl SshAdapter {
    fn session(&self, connection: SshConnection, settings: SshSettings) -> Box<dyn AdapterSession> {
        let connection = Arc::new(connection);
        let place = Arc::new(Place::new(settings));
        Box::new(SshSession {
            installer: SshInstaller::new(connection.clone(), place.clone()),
            connection,
            place,
            handles: self.handles.clone(),
            site: OnceCell::new(),
        })
    }
}

struct SshSession {
    connection: Arc<SshConnection>,
    installer: SshInstaller,
    place: Arc<Place>,
    handles: BTreeSet<OperationId>,
    site: OnceCell<Site>,
}

impl SshSession {
    /// Looks for the site once per connection. A failure is not remembered.
    async fn site(&self, context: &RunContext) -> Result<&Site> {
        self.site
            .get_or_try_init(|| Site::find(&self.connection, &self.place, context))
            .await
    }

    /// All operations need the same things, so one check covers them.
    async fn check_reading(
        &self,
        context: &RunContext,
    ) -> Result<(CapabilityState, Option<String>)> {
        let check = async {
            let site = self.site(context).await?;
            site.is_multisite(&self.connection, context).await
        };
        let Err(error) = check.await else {
            return Ok((CapabilityState::Supported, None));
        };
        let state = match error.code {
            ErrorCode::Unsupported => CapabilityState::Unsupported,
            ErrorCode::PermissionDenied => CapabilityState::Denied,
            ErrorCode::WordpressError | ErrorCode::WpCliFailed => CapabilityState::Unavailable,
            _ => return Err(error),
        };
        Ok((state, Some(error.message)))
    }
}

#[async_trait]
impl AdapterSession for SshSession {
    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity> {
        let site = self.site(context).await?;
        site.identify(&self.connection, context).await
    }

    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>> {
        let (state, reason) = self.check_reading(context).await?;
        operations
            .iter()
            .map(|operation| {
                let (state, reason) = if self.handles.contains(operation) {
                    (state, reason.clone())
                } else {
                    (CapabilityState::Unsupported, Some(NOT_POSSIBLE.to_owned()))
                };
                Ok(CapabilityReport {
                    capability: CapabilityId::try_from(operation.as_str().to_owned()).map_err(
                        |_| {
                            WpKeepError::harmless(
                                ErrorCode::InvalidInput,
                                "This name can't be a capability.",
                            )
                        },
                    )?,
                    adapter: AdapterKind::SSH,
                    state,
                    reason,
                    checked_at: OffsetDateTime::now_utc(),
                })
            })
            .collect()
    }

    async fn run(
        &self,
        operation: &OperationId,
        input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        if !self.handles.contains(operation) {
            return Err(WpKeepError::harmless(ErrorCode::Unsupported, NOT_POSSIBLE));
        }
        let site = self.site(context).await?;
        if *operation == SystemInfo::ID {
            answer(site.system_info(&self.connection, context).await?)
        } else if *operation == ThemesList::ID {
            answer(site.themes(&self.connection, context).await?)
        } else if *operation == SiteCheck::ID {
            answer(site.check(&self.connection, context).await?)
        } else if *operation == CronStatus::ID {
            answer(site.cron(&self.connection, context).await?)
        } else if *operation == CronRun::ID {
            answer(site.run_cron(&self.connection, context).await?)
        } else if *operation == SiteHealth::ID {
            answer(site.health(&self.connection, context).await?)
        } else if *operation == SiteBackup::ID {
            let sink = context.backup.as_deref().ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "This backup has no place to go to.",
                )
            })?;
            let wanted = question(input)?;
            answer(
                site.back_up(&wanted, sink, &self.connection, context)
                    .await?,
            )
        } else if *operation == SiteRestore::ID {
            let source = context.restore.as_deref().ok_or_else(no_source)?;
            let wanted = question(input)?;
            answer(
                site.restore(&wanted, source, &self.connection, context)
                    .await?,
            )
        } else if *operation == PluginsActivate::ID {
            let PluginsActivateInput { files } = question(input)?;
            let switch = Switch::On(&files);
            answer(site.switch(switch, &self.connection, context).await?)
        } else if *operation == PluginsDeactivate::ID {
            let PluginsDeactivateInput { files, all } = question(input)?;
            let switch = Switch::Off { files: &files, all };
            answer(site.switch(switch, &self.connection, context).await?)
        } else if *operation == ThemesActivate::ID {
            let wanted = question(input)?;
            answer(site.use_theme(&wanted, &self.connection, context).await?)
        } else if *operation == PluginsUpdate::ID || *operation == ThemesUpdate::ID {
            let kind = if *operation == PluginsUpdate::ID {
                Kind::Plugin
            } else {
                Kind::Theme
            };
            let wanted = question(input)?;
            answer(
                site.update(kind, &wanted, &self.connection, context)
                    .await?,
            )
        } else if *operation == PluginsPutBack::ID || *operation == ThemesPutBack::ID {
            let kind = if *operation == PluginsPutBack::ID {
                Kind::Plugin
            } else {
                Kind::Theme
            };
            let source = context.restore.as_deref().ok_or_else(no_source)?;
            let wanted = question(input)?;
            answer(
                site.put_one_back(kind, &wanted, source, &self.connection, context)
                    .await?,
            )
        } else if *operation == WordpressUpdate::ID {
            let wanted = question(input)?;
            answer(
                site.update_wordpress(&wanted, &self.connection, context)
                    .await?,
            )
        } else {
            answer(site.plugins(&self.connection, context).await?)
        }
    }

    fn found_settings(&self) -> BTreeMap<String, String> {
        self.place.to_save()
    }

    fn installer(&self) -> Option<&dyn AgentInstaller> {
        Some(&self.installer)
    }

    async fn close(&self) {
        self.connection.close().await;
    }
}

fn no_source() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "There is no backup to restore from.",
    )
}

fn question<T: DeserializeOwned>(input: Value) -> Result<T> {
    serde_json::from_value(input)
        .map_err(|_| WpKeepError::harmless(ErrorCode::InvalidInput, "This request isn't valid."))
}

fn answer(output: impl Serialize) -> Result<Value> {
    serde_json::to_value(output).map_err(|_| {
        WpKeepError::harmless(
            ErrorCode::InvalidResponse,
            "The site sent an answer WPKeep doesn't understand.",
        )
    })
}
