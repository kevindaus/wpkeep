use async_trait::async_trait;

use super::{ConnectionProfile, ProfileId, Result, Site, SiteId};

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
