//! What the interface sees. No type here can hold a stored secret.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use ts_rs::TS;
use uuid::Uuid;
use wpkeep_agent::{AgentAbout, FoundSite, Removal};
use wpkeep_core::{
    connections::{LogKind, LogLine, SiteDetails, SiteSnapshot},
    contracts::{
        BackupId, ConnectionStatus, Environment, ErrorCode, FileChange, OldFilesId, Operation,
        Outcome, ProfileId, ProfileState, RunId, SiteId, UserAction, WpKeepError,
    },
    health::{Check, Finding, Level},
    operations::{
        BackupSchedule, BackupScope, BackupSettings, CronSettings, Plugin, PluginsList,
        PluginsListOutput, SiteCheck, SiteCheckOutput, SystemInfo, SystemInfoOutput, Theme,
        ThemesList, ThemesListOutput, UpdateKind, UpdateSettings,
    },
};
use wpkeep_infra::{
    BackupRecord, BackupState, ClaudeAccess, ClaudeAsked, OldFilesRecord, SavedAnswer, StartedBy,
};
use wpkeep_sftp::FoundFolder;

use crate::claude::RequestState;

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
            found_address: site
                .identity
                .map(|identity| identity.home_url)
                .filter(|address| !address.is_empty()),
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

/// A folder with WordPress in it, to choose from.
#[derive(Debug, Serialize, TS)]
pub struct FoundFolderView {
    pub folder: String,
    pub wordpress_version: Option<String>,
}

impl From<FoundFolder> for FoundFolderView {
    fn from(found: FoundFolder) -> Self {
        Self {
            folder: found.folder,
            wordpress_version: found.wordpress_version,
        }
    }
}

/// What a new agent says about its site. The user decides whether it is the
/// right one.
#[derive(Debug, Serialize, TS)]
pub struct AgentSiteView {
    pub address: String,
    pub name: String,
    pub wordpress_version: String,
    pub php_version: String,
    /// The address that WPKeep knows, if the agent is on another site.
    pub instead_of: Option<String>,
}

impl From<FoundSite> for AgentSiteView {
    fn from(FoundSite { site, instead_of }: FoundSite) -> Self {
        Self {
            address: site.identity.home_url,
            name: site.name,
            wordpress_version: site.wordpress_version,
            php_version: site.php_version,
            instead_of,
        }
    }
}

/// An agent that is in use.
#[derive(Debug, Serialize, TS)]
pub struct AgentView {
    pub address: String,
    pub folder: String,
    pub version: String,
    /// The newer version that this copy of WPKeep can give it.
    pub update: Option<String>,
}

impl From<AgentAbout> for AgentView {
    fn from(about: AgentAbout) -> Self {
        Self {
            address: about.address,
            folder: about.folder,
            version: about.version,
            update: about.update,
        }
    }
}

/// A file of this computer that the user chose.
#[derive(Clone, Debug, Serialize, TS)]
pub struct ChosenFileView {
    /// Stands for its path, which the interface never gets.
    #[ts(type = "string")]
    pub id: Uuid,
    pub name: String,
    #[ts(type = "number")]
    pub size: u64,
    /// Folders can't be uploaded.
    pub is_file: bool,
}

/// What WPKeep kept before it replaced or deleted something on a site.
#[derive(Clone, Debug, Serialize, TS)]
pub struct OldFilesView {
    #[ts(type = "string")]
    pub id: OldFilesId,
    pub path: String,
    pub change: FileChange,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub kept_at: OffsetDateTime,
    /// More than one for a folder with something in it.
    pub entries: u32,
    #[ts(type = "number")]
    pub size: u64,
}

impl From<OldFilesRecord> for OldFilesView {
    fn from(record: OldFilesRecord) -> Self {
        Self {
            id: record.id,
            path: record.path,
            change: record.change,
            kept_at: record.kept_at,
            entries: record.entries,
            size: record.size,
        }
    }
}

/// How far an upload or a download is.
#[derive(Clone, Debug, Serialize, TS)]
pub struct TransferView {
    /// The name that the interface gave it.
    pub request: String,
    #[ts(type = "number")]
    pub done: u64,
    #[ts(type = "number | null")]
    pub total: Option<u64>,
}

#[derive(Debug, Serialize, TS)]
pub struct AgentRemovedView {
    pub folder: String,
    /// If not, the user has to delete the folder.
    pub is_gone: bool,
    /// A folder beside the website that WPKeep couldn't look for.
    pub may_be_left: Option<String>,
}

impl From<Removal> for AgentRemovedView {
    fn from(removal: Removal) -> Self {
        Self {
            folder: removal.folder,
            is_gone: removal.is_gone,
            may_be_left: removal.may_be_left,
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

/// One attempt to back up a site.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct BackupView {
    #[ts(type = "string")]
    pub id: BackupId,
    #[ts(type = "\"hand\" | \"schedule\" | \"update\" | \"restore\"")]
    pub started_by: StartedBy,
    pub scope: BackupScope,
    #[ts(type = "\"running\" | \"complete\" | \"failed\" | \"cancelled\"")]
    pub state: BackupState,
    pub problem: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub ended_at: Option<OffsetDateTime>,
    /// In bytes, on this computer.
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub files: u64,
    #[ts(type = "number")]
    pub links: u64,
    pub changed_files: u32,
    pub wordpress_version: Option<String>,
    pub plugins: Option<u32>,
    pub is_kept: bool,
    /// The file of a complete backup was moved or deleted.
    pub is_missing: bool,
    /// While it runs.
    pub progress: Option<BackupProgress>,
}

#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct BackupProgress {
    pub stage: BackupStage,
    /// In bytes, before compression.
    #[ts(type = "number")]
    pub done: u64,
    /// About how much there is, if the server could tell.
    #[ts(type = "number | null")]
    pub total: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BackupStage {
    /// For another backup on the same server.
    Waiting,
    Copying,
    Checking,
}

impl BackupProgress {
    #[must_use]
    pub fn at(stage: BackupStage) -> Self {
        Self {
            stage,
            done: 0,
            total: None,
        }
    }
}

impl BackupView {
    #[must_use]
    pub fn new(backup: BackupRecord, progress: Option<BackupProgress>) -> Self {
        Self {
            is_missing: backup.state == BackupState::Complete && !backup.file.is_file(),
            id: backup.id,
            started_by: backup.started_by,
            scope: backup.scope,
            state: backup.state,
            problem: backup.problem,
            started_at: backup.started_at,
            ended_at: backup.ended_at,
            size: backup.size,
            files: backup.contents.files,
            links: backup.contents.links,
            changed_files: backup.changed_files,
            wordpress_version: backup.wordpress_version,
            plugins: backup.plugins,
            is_kept: backup.is_kept,
            progress,
        }
    }
}

/// One update of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UpdateItem {
    pub kind: UpdateKind,
    /// The plugin's file or the theme's folder. Empty for WordPress.
    pub name: String,
    /// What the user calls it.
    pub label: String,
    pub from: String,
    pub to: String,
    pub state: UpdateState,
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    Waiting,
    Working,
    Done,
    /// Nothing changed.
    Failed,
    Unsure,
    /// It broke the site, so its old version is there again.
    PutBack,
    NotStarted,
}

/// The updates of one site, or how the last ones ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UpdateRunView {
    #[ts(type = "string")]
    pub id: RunId,
    #[ts(type = "string")]
    pub site: SiteId,
    pub by: UpdatedBy,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub ended_at: Option<OffsetDateTime>,
    pub stage: UpdateRunStage,
    pub items: Vec<UpdateItem>,
    /// Why it ended early.
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdatedBy {
    Hand,
    Schedule,
}

/// What WPKeep updates by itself, for one site or for all that have no
/// settings of their own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, TS)]
pub struct UpdateSettingsView {
    pub settings: UpdateSettings,
    pub is_own: bool,
}

/// What the list of sites shows about automatic updates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, TS)]
pub struct SiteUpdatesView {
    #[ts(type = "string")]
    pub site: SiteId,
    /// The user agreed to have this site updated.
    pub is_covered: bool,
    /// It doesn't follow the settings for all sites.
    pub is_own: bool,
    /// Never for a site that isn't covered.
    pub schedule: BackupSchedule,
    /// Why WPKeep waits for the user to look at the site.
    pub stopped: Option<String>,
    /// Whether an update makes a backup that has the plugins and themes.
    pub can_put_back: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRunStage {
    Waiting,
    Checking,
    BackingUp,
    Updating,
    /// It got to the last update. Single ones can have failed.
    Done,
    Failed,
    Stopped,
}

impl UpdateRunStage {
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Done | Self::Failed | Self::Stopped)
    }
}

/// A restore of one site, or how the last one ended.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct RestoreView {
    #[ts(type = "string")]
    pub backup: BackupId,
    /// When that backup was made.
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub from: OffsetDateTime,
    pub stage: RestoreStage,
    /// What was sent, in bytes.
    #[ts(type = "number")]
    pub done: u64,
    #[ts(type = "number | null")]
    pub total: Option<u64>,
    /// Why it failed, or what is wrong with the site after a restore that
    /// worked.
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RestoreStage {
    /// Whether the backup is still whole.
    Checking,
    /// The site as it is now.
    BackingUp,
    Sending,
    /// The site changes. From here on, nobody can stop it.
    Restoring,
    Testing,
    Done,
    Failed,
    Cancelled,
}

impl RestoreStage {
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    #[must_use]
    pub const fn can_stop(self) -> bool {
        matches!(self, Self::Checking | Self::BackingUp | Self::Sending)
    }
}

/// What the list of sites shows about backups.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct SiteBackupView {
    #[ts(type = "string")]
    pub site: SiteId,
    /// The newest complete one whose file is still there.
    #[serde(with = "time::serde::rfc3339::option")]
    #[ts(type = "string | null")]
    pub last_at: Option<OffsetDateTime>,
    pub before_update: bool,
}

/// How WPKeep last asked a site to run its overdue tasks.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct CronView {
    pub state: CronState,
    /// Why no task ran, or why some may not have.
    pub problem: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub asked_at: OffsetDateTime,
}

/// How often sites run their overdue tasks.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct CronSettingsView {
    /// For all live sites without their own.
    pub shared: CronSettings,
    /// Nothing if the site has none, or if no site was asked about.
    pub own: Option<CronSettings>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CronState {
    /// WordPress answered. It doesn't say what it ran.
    Asked,
    /// WordPress was still busy when WPKeep stopped waiting.
    Working,
    /// The address was blocked, so WPKeep ran the tasks over SSH.
    Ran,
    /// The same, but WordPress's lock was set.
    Locked,
    Failed,
}

/// What WPKeep found when it last checked the health of a site.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct HealthView {
    #[ts(type = "string")]
    pub site: SiteId,
    /// Problems first.
    pub findings: Vec<FindingView>,
    /// What WPKeep can't tell.
    pub unknown: Vec<Check>,
    /// Whether a connection could read the site's settings.
    pub has_settings: bool,
    /// Whether the website answered WPKeep.
    pub has_outside: bool,
    /// Why reading the settings failed.
    pub problem: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub checked_at: OffsetDateTime,
}

#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct FindingView {
    pub finding: Finding,
    pub level: Level,
    /// The user doesn't want to be told about it on this site.
    pub ignored: bool,
}

/// Whether visitors can use a website, as seen from this computer.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct UptimeView {
    #[ts(type = "string")]
    pub site: SiteId,
    pub state: UptimeState,
    /// Why it isn't up, or why nobody knows.
    pub problem: Option<String>,
    /// When WPKeep first saw this state. Starts again with the app.
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub since: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub checked_at: OffsetDateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UptimeState {
    Up,
    Down,
    /// Such as when a firewall stops WPKeep but lets visitors in.
    Unclear,
}

/// The connection to Claude.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct ClaudeView {
    pub is_on: bool,
    #[ts(type = "string[]")]
    pub sites: Vec<SiteId>,
    /// The Claude app takes extensions on this kind of computer.
    pub can_connect: bool,
    /// The newest first.
    pub asked: Vec<ClaudeAskedView>,
    /// Changes that Claude asked for since WPKeep started, the oldest first.
    pub requests: Vec<ClaudeRequestView>,
}

/// A change that Claude asked for.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct ClaudeRequestView {
    #[ts(type = "string")]
    pub id: Uuid,
    pub site_name: String,
    /// Visitors use this site.
    pub is_live: bool,
    pub title: String,
    pub details: Vec<String>,
    pub state: RequestState,
    pub problem: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub expires_at: OffsetDateTime,
}

#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct ClaudeAskedView {
    #[serde(with = "time::serde::rfc3339")]
    #[ts(type = "string")]
    pub at: OffsetDateTime,
    pub tool: String,
    /// Empty when it was about all shared sites.
    pub site_names: Vec<String>,
    pub was_answered: bool,
    /// What Claude wanted to change.
    pub change: Option<String>,
    /// `allowed`, `denied`, `done` or `failed`. Empty without an answer.
    pub outcome: Option<String>,
}

impl ClaudeView {
    #[must_use]
    pub fn new(
        access: ClaudeAccess,
        asked: Vec<ClaudeAsked>,
        requests: Vec<ClaudeRequestView>,
    ) -> Self {
        Self {
            is_on: access.is_on,
            sites: access.sites.into_iter().collect(),
            can_connect: crate::claude::CAN_CONNECT,
            asked: asked
                .into_iter()
                .map(|one| ClaudeAskedView {
                    at: one.at,
                    tool: one.tool,
                    site_names: one.site_names,
                    was_answered: one.was_answered,
                    change: one.change,
                    outcome: one.outcome,
                })
                .collect(),
            requests,
        }
    }
}

/// How one site, or every site without its own settings, is backed up.
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
pub struct BackupSettingsView {
    pub settings: BackupSettings,
    /// This site has settings of its own.
    pub is_own: bool,
    pub folder: String,
    /// WPKeep's own folder, not one that the user chose.
    pub is_usual_folder: bool,
    /// What the backups of this site, or of all sites, take on this computer.
    #[ts(type = "number")]
    pub used: u64,
    /// Where new backups go. Unknown if the folder isn't there.
    #[ts(type = "number | null")]
    pub free: Option<u64>,
}

/// The one secret that WPKeep shows, so that the user can keep it elsewhere.
#[derive(Serialize, TS)]
pub struct RecoveryCodeView {
    pub code: String,
    /// The user said that they saved it.
    pub is_saved: bool,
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
    /// Empty if only its files were seen, which don't say it.
    pub known_address: String,
    /// Empty for the same reason.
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
