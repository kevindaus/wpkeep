use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{
        Adapter, AdapterKind, AdapterSession, Authentication, CapabilityId, CapabilityReport,
        CapabilityState, ConnectionProfile, Effect, ErrorCode, IdentityStrength,
        InstallationIdentity, Operation, OperationId, Purpose, Result, RunContext, Signer,
        UserAction, WpKeepError,
    },
    operations::{
        PluginsList, PluginsListOutput, SiteCheck, SiteCheckOutput, SystemInfo, SystemInfoOutput,
        ThemesList, ThemesListOutput,
    },
};

use crate::{
    AgentAddress, AgentClient, Call,
    problem::{Problem, tidy},
    settings,
};

const STATUS: OperationId = OperationId::from_static("system.status");
const IDENTIFY: OperationId = OperationId::from_static("system.identify");
const NOT_POSSIBLE: &str = "WPKeep can't do this through its agent.";

/// Reads WordPress sites through the WPKeep Agent.
pub struct AgentAdapter {
    client: AgentClient,
    handles: BTreeSet<OperationId>,
}

impl AgentAdapter {
    #[must_use]
    pub fn new(client: AgentClient) -> Self {
        Self {
            client,
            handles: BTreeSet::from([
                SystemInfo::ID,
                PluginsList::ID,
                ThemesList::ID,
                SiteCheck::ID,
            ]),
        }
    }
}

#[async_trait]
impl Adapter for AgentAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::AGENT
    }

    fn handles(&self) -> &BTreeSet<OperationId> {
        &self.handles
    }

    fn check_settings(&self, settings: &BTreeMap<String, String>) -> Result<()> {
        settings::read(settings).map(|_| ())
    }

    /// Nothing stays open between requests. This finds out whether the agent
    /// answers and accepts the key.
    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        let address = settings::read(&profile.settings)?;
        let credential = profile.credential.ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::CredentialNotFound,
                "The key for this site's agent is missing. Pair it again.",
            )
            .with_action(UserAction::UpdateCredentials)
        })?;
        let purpose = Purpose {
            site_id: profile.site_id,
            profile_id: profile.id,
            adapter: AdapterKind::AGENT,
        };
        let session = AgentSession {
            client: self.client.clone(),
            address,
            signer: authentication.signer(credential, &purpose).await?,
            handles: self.handles.clone(),
            closed: AtomicBool::new(false),
        };
        context.step(format!("Asking the agent at {}.", session.address.host()));
        let status = session.status(context).await?;
        context.step(format!(
            "The agent answers. It has version {} and runs with PHP {}.",
            tidy(&status.agent_version),
            tidy(&status.php_version)
        ));
        Ok(Box::new(session))
    }
}

struct AgentSession {
    client: AgentClient,
    address: AgentAddress,
    signer: Box<dyn Signer>,
    handles: BTreeSet<OperationId>,
    closed: AtomicBool,
}

#[derive(Deserialize)]
struct Status {
    agent_version: String,
    php_version: String,
    /// What this agent can do and is allowed to.
    operations: Vec<String>,
}

#[derive(Deserialize)]
struct Identity {
    home_url: String,
    database_hash: Option<String>,
}

#[derive(Deserialize)]
struct Check {
    problem: Option<Problem>,
}

impl AgentSession {
    async fn status(&self, context: &RunContext) -> Result<Status> {
        self.ask(STATUS, 1, context).await
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        operation: OperationId,
        version: u32,
        context: &RunContext,
    ) -> Result<T> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(WpKeepError::harmless(
                ErrorCode::ConnectionLost,
                "The connection to this site's agent was closed.",
            ));
        }
        let call = Call {
            operation,
            version,
            run: context.run_id,
            // No read needs any.
            input: json!({}),
        };
        let work = self.client.send(&self.address, self.signer.as_ref(), &call);
        let output = context.limit(Effect::None, work).await?;
        serde_json::from_value(output).map_err(|_| unreadable())
    }

    async fn identity(&self, context: &RunContext) -> Result<InstallationIdentity> {
        context.step("Starting WordPress to ask for its address.");
        let found: Identity = self.ask(IDENTIFY, 1, context).await?;
        let usual = |url: &str| url.starts_with("http://") || url.starts_with("https://");
        let is_hash = |hash: &String| {
            hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        if !usual(&found.home_url)
            || found.home_url.len() > 2000
            || found.home_url.chars().any(char::is_control)
            || !found.database_hash.as_ref().is_none_or(is_hash)
        {
            return Err(unreadable());
        }
        Ok(InstallationIdentity {
            home_url: found.home_url,
            database_hash: found.database_hash,
            agent_id: Some(self.address.agent()),
            strength: IdentityStrength::Verified,
        })
    }
}

#[async_trait]
impl AdapterSession for AgentSession {
    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity> {
        self.identity(context).await
    }

    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>> {
        let granted = self.status(context).await?.operations;
        // Every operation needs WordPress, so one start covers them.
        let broken = match self.identity(context).await {
            Ok(_) => None,
            Err(error) if error.code == ErrorCode::WordpressError => Some(error.message),
            Err(error) => return Err(error),
        };
        operations
            .iter()
            .map(|operation| {
                let (state, reason) = if !self.handles.contains(operation) {
                    (CapabilityState::Unsupported, Some(NOT_POSSIBLE.to_owned()))
                } else if !granted.iter().any(|name| name == operation.as_str()) {
                    (
                        CapabilityState::Denied,
                        Some(
                            "This site's agent isn't allowed to do that, or it is too old."
                                .to_owned(),
                        ),
                    )
                } else if *operation == SiteCheck::ID {
                    // It says what is wrong with a site that doesn't start.
                    (CapabilityState::Supported, None)
                } else if let Some(reason) = &broken {
                    (CapabilityState::Unavailable, Some(reason.clone()))
                } else {
                    (CapabilityState::Supported, None)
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
                    adapter: AdapterKind::AGENT,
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
        _input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        let output = if *operation == SystemInfo::ID {
            let info: SystemInfoOutput = self
                .ask(SystemInfo::ID, SystemInfo::VERSION, context)
                .await?;
            serde_json::to_value(info)
        } else if *operation == PluginsList::ID {
            let mut list: PluginsListOutput = self
                .ask(PluginsList::ID, PluginsList::VERSION, context)
                .await?;
            for plugin in &mut list.plugins {
                plugin.version = tidy(&plugin.version);
                plugin.name = tidy(&plugin.name);
                if plugin.name.is_empty() {
                    plugin.name.clone_from(&plugin.file);
                }
            }
            serde_json::to_value(list)
        } else if *operation == ThemesList::ID {
            let mut list: ThemesListOutput = self
                .ask(ThemesList::ID, ThemesList::VERSION, context)
                .await?;
            for theme in &mut list.themes {
                theme.version = tidy(&theme.version);
                theme.name = tidy(&theme.name);
                if theme.name.is_empty() {
                    theme.name.clone_from(&theme.folder);
                }
            }
            serde_json::to_value(list)
        } else if *operation == SiteCheck::ID {
            let check: Check = self.ask(SiteCheck::ID, SiteCheck::VERSION, context).await?;
            serde_json::to_value(SiteCheckOutput {
                problem: check.problem.map(|problem| problem.explain()),
            })
        } else {
            return Err(WpKeepError::harmless(ErrorCode::Unsupported, NOT_POSSIBLE));
        };
        output.map_err(|_| unreadable())
    }

    async fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn unreadable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidResponse,
        "The agent gave an answer that WPKeep doesn't understand.",
    )
}
