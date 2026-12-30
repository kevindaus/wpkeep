//! What the interface sees. No type here can hold a stored secret.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;
use wpkeep_core::{
    connections::{LogKind, LogLine, SiteDetails, SiteSnapshot},
    contracts::{
        ConnectionStatus, Environment, ErrorCode, Operation, Outcome, ProfileId, ProfileState,
        SiteId, UserAction, WpKeepError,
    },
    operations::{
        Plugin, PluginsList, PluginsListOutput, SiteCheck, SiteCheckOutput, SystemInfo,
        SystemInfoOutput, Theme, ThemesList, ThemesListOutput,
    },
};
use wpkeep_infra::SavedAnswer;

#[derive(Debug, Serialize, TS)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    /// The kinds of connection that this build offers.
    pub connection_kinds: Vec<String>,
    /// Whether this build can update itself.
    pub updates: bool,
}

/// A newer version that the user can install.
#[derive(Clone, Debug, Serialize, TS)]
pub struct UpdateView {
    pub version: String,
    /// The text of the GitHub release. It is not signed, so it is only text.
    pub notes: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VaultView {
    Ready,
    /// The user must unlock the system's own vault.
    Locked,
    Absent,
    EnterPassphrase,
    ChoosePassphrase,
}

#[derive(Debug, Serialize, TS)]
pub struct SiteView {
    #[ts(type = "string")]
    pub id: SiteId,
    pub name: String,
    pub url: String,
    pub environment: Environment,
    #[ts(type = "string | null")]
    pub linked_site: Option<SiteId>,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub paused: bool,
    pub status: ConnectionStatus,
    /// The address that WordPress itself gave, once it was reached.
    pub found_address: Option<String>,
    pub profiles: Vec<ProfileView>,
}

#[derive(Debug, Serialize, TS)]
pub struct ProfileView {
    #[ts(type = "string")]
    pub id: ProfileId,
    pub kind: String,
    pub enabled: bool,
    pub has_credential: bool,
    pub settings: BTreeMap<String, String>,
    pub state: ProfileState,
    pub last_error: Option<ErrorCode>,
    /// The full reason, while WPKeep still knows it.
    pub problem: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub last_checked_at: Option<OffsetDateTime>,
}

impl From<SiteSnapshot> for SiteView {
    fn from(snapshot: SiteSnapshot) -> Self {
        let SiteSnapshot {
            site,
            status,
            profiles,
            mut problems,
        } = snapshot;
        Self {
            id: site.id,
            name: site.name,
            url: site.url,
            environment: site.environment,
            linked_site: site.linked_site,
            category: site.category,
            tags: site.tags,
            paused: site.paused,
            status,
            found_address: site.identity.map(|identity| identity.home_url),
            profiles: profiles
                .into_iter()
                .map(|profile| ProfileView {
                    id: profile.id,
                    kind: profile.kind.to_string(),
                    enabled: profile.enabled,
                    has_credential: profile.credential.is_some(),
                    settings: profile.settings,
                    state: profile.state,
                    last_error: profile.last_error,
                    problem: problems.remove(&profile.id),
                    last_checked_at: profile.last_checked_at,
                })
                .collect(),
        }
    }
}

/// One step of connecting.
#[derive(Debug, Serialize, TS)]
pub struct LogLineView {
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub at: OffsetDateTime,
    #[ts(type = "\"step\" | \"failed\" | \"connected\"")]
    pub kind: &'static str,
    pub text: String,
}

impl From<LogLine> for LogLineView {
    fn from(line: LogLine) -> Self {
        Self {
            at: line.at,
            kind: match line.kind {
                LogKind::Step => "step",
                LogKind::Failed => "failed",
                LogKind::Connected => "connected",
            },
            text: line.text,
        }
    }
}

/// What a site had when WPKeep last read it.
#[derive(Debug, PartialEq, Serialize, TS)]
pub struct SoftwareView {
    #[ts(type = "string")]
    pub site: SiteId,
    /// Nothing until they were read once.
    pub info: Option<SystemInfoOutput>,
    pub plugins: Option<Vec<Plugin>>,
    pub themes: Option<Vec<Theme>>,
    /// Why WordPress didn't start when that was last checked.
    pub problem: Option<String>,
    /// When the oldest of these was read.
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub read_at: OffsetDateTime,
}

impl SoftwareView {
    #[must_use]
    pub fn new(site: SiteId, read_at: OffsetDateTime) -> Self {
        Self {
            site,
            info: None,
            plugins: None,
            themes: None,
            problem: None,
            read_at,
        }
    }

    /// An answer that this version can't read counts as not read.
    pub fn add(&mut self, saved: SavedAnswer) {
        self.read_at = self.read_at.min(saved.read_at);
        if saved.operation == PluginsList::ID {
            let list = serde_json::from_value::<PluginsListOutput>(saved.answer);
            self.plugins = list.ok().map(|list| list.plugins);
        } else if saved.operation == ThemesList::ID {
            let list = serde_json::from_value::<ThemesListOutput>(saved.answer);
            self.themes = list.ok().map(|list| list.themes);
        } else if saved.operation == SiteCheck::ID {
            let check = serde_json::from_value::<SiteCheckOutput>(saved.answer);
            self.problem = check.ok().and_then(|check| check.problem);
        } else if saved.operation == SystemInfo::ID {
            self.info = serde_json::from_value(saved.answer).ok();
        }
    }
}

/// A server key that the user must look at before WPKeep logs in.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
pub struct HostKeyView {
    pub server: String,
    pub algorithm: String,
    pub fingerprint: String,
    /// The one accepted before, if the server's key has changed.
    pub known_fingerprint: Option<String>,
}

/// A different WordPress site than the one on record.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
pub struct OtherSiteView {
    #[ts(type = "string")]
    pub finding: Uuid,
    pub known_address: String,
    pub found_address: String,
}

/// What the user enters about a site.
#[derive(Debug, Deserialize, TS)]
pub struct SiteForm {
    pub name: String,
    pub url: String,
    pub environment: Environment,
    #[ts(type = "string | null")]
    pub linked_site: Option<SiteId>,
    pub category: Option<String>,
    pub tags: Vec<String>,
}

impl From<SiteForm> for SiteDetails {
    fn from(form: SiteForm) -> Self {
        Self {
            name: form.name,
            url: form.url,
            environment: form.environment,
            linked_site: form.linked_site,
            category: form.category,
            tags: form.tags,
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct RunView {
    /// Which connection was used, for information only.
    pub adapter: Option<String>,
    pub attempts: u32,
    #[ts(type = "unknown")]
    pub result: Value,
}

impl RunView {
    pub fn from_outcome(outcome: Outcome<Value>) -> Result<Self, ErrorView> {
        Ok(Self {
            result: outcome.result?,
            adapter: outcome.meta.adapter.map(|kind| kind.to_string()),
            attempts: outcome.meta.attempts,
        })
    }
}

#[derive(Debug, Serialize, TS)]
pub struct ErrorView {
    pub code: ErrorCode,
    pub message: String,
    pub action: Option<UserAction>,
}

impl From<WpKeepError> for ErrorView {
    fn from(error: WpKeepError) -> Self {
        Self {
            code: error.code,
            message: error.message,
            action: error.action,
        }
    }
}
