use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{
    AdapterKind, ConnectionProfile, ErrorCode, OperationId, ProfileId, Result, RunId, Site, SiteId,
};

/// Keeps sites and profiles between runs of the app.
#[async_trait]
pub trait SiteStore: Send + Sync {
    /// Adds the site, or replaces the one with the same ID.
    async fn save_site(&self, site: &Site) -> Result<()>;
    async fn sites(&self) -> Result<Vec<Site>>;
    /// Also deletes the site's profiles and stored credentials. It cannot
    /// reach the vault, so call `CredentialStore::remove_site` first.
    async fn delete_site(&self, site: SiteId) -> Result<()>;

    /// Adds the profile, or replaces the one with the same ID.
    async fn save_profile(&self, profile: &ConnectionProfile) -> Result<()>;
    async fn profiles(&self, site: SiteId) -> Result<Vec<ConnectionProfile>>;
    async fn delete_profile(&self, profile: ProfileId) -> Result<()>;
}

/// The record of one operation. It never contains the input or the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationRun {
    pub id: RunId,
    pub site_id: SiteId,
    /// Kept as text, because the record outlives the site.
    pub site_name: String,
    pub operation: OperationId,
    pub adapter: Option<AdapterKind>,
    pub state: RunState,
    pub error: Option<ErrorCode>,
    pub started_at: OffsetDateTime,
    pub ended_at: Option<OffsetDateTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    OutcomeUnknown,
}

/// The audit log: what ran, on which site, and how it ended.
#[async_trait]
pub trait RunStore: Send + Sync {
    /// Adds the run, or replaces the one with the same ID.
    async fn save_run(&self, run: &OperationRun) -> Result<()>;

    /// Marks runs that were cut off when the app closed. Nobody knows how
    /// they ended. Call it once at startup, before anything runs.
    async fn mark_interrupted_runs(&self) -> Result<()>;

    /// The newest runs first.
    async fn recent_runs(&self, limit: u32) -> Result<Vec<OperationRun>>;
}
