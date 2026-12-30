use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{AdapterKind, AgentId, CredentialRef, ErrorCode, ProfileId, Risk, SiteId};

/// One registered WordPress installation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub id: SiteId,
    pub name: String,
    pub url: String,
    pub environment: Environment,
    /// For example, the production site that this staging site copies.
    pub linked_site: Option<SiteId>,
    /// Works like a folder, so a site has at most one.
    pub category: Option<String>,
    /// In lowercase and in order, without repeats.
    pub tags: Vec<String>,
    /// Empty until an adapter first verifies the site.
    pub identity: Option<InstallationIdentity>,
    pub adapter_order: Vec<AdapterKind>,
    pub policy: SitePolicy,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    Production,
    Staging,
    Development,
}

/// How WPKeep recognizes the same installation again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationIdentity {
    pub home_url: String,
    /// SHA-256 of the database host, name and table prefix, joined by zero
    /// bytes, in lowercase hexadecimal. Every adapter must do the same.
    pub database_hash: Option<String>,
    pub agent_id: Option<AgentId>,
    pub strength: IdentityStrength,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityStrength {
    /// WordPress itself reported these values.
    Verified,
    /// WordPress files exist at the path, and nothing more is known.
    PathOnly,
}

/// One way to reach a site. It holds no secret, only a reference to one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: ProfileId,
    pub site_id: SiteId,
    pub kind: AdapterKind,
    pub enabled: bool,
    pub credential: Option<CredentialRef>,
    /// Settings that only the matching adapter understands and checks.
    pub settings: BTreeMap<String, String>,
    pub state: ProfileState,
    pub last_error: Option<ErrorCode>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_checked_at: Option<OffsetDateTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ProfileState {
    Unverified,
    Ok,
    Offline,
    ActionNeeded,
}

/// What the user allows on a site. This is separate from what the site can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SitePolicy {
    pub allow_sensitive: bool,
    pub allow_change: bool,
    pub allow_destructive: bool,
    pub confirm_every_change: bool,
}

impl SitePolicy {
    /// Production sites start with a confirmation for every change.
    #[must_use]
    pub const fn default_for(environment: Environment) -> Self {
        Self {
            allow_sensitive: true,
            allow_change: true,
            allow_destructive: true,
            confirm_every_change: matches!(environment, Environment::Production),
        }
    }

    #[must_use]
    pub const fn allows(self, risk: Risk) -> bool {
        match risk {
            Risk::Read => true,
            Risk::Sensitive => self.allow_sensitive,
            Risk::Change => self.allow_change,
            Risk::Destructive => self.allow_destructive,
        }
    }

    #[must_use]
    pub const fn needs_confirmation(self, risk: Risk) -> bool {
        match risk {
            Risk::Read => false,
            Risk::Change => self.confirm_every_change,
            Risk::Sensitive | Risk::Destructive => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_and_sensitive_work_always_needs_confirmation() {
        for environment in [
            Environment::Production,
            Environment::Staging,
            Environment::Development,
        ] {
            let policy = SitePolicy::default_for(environment);
            assert!(policy.needs_confirmation(Risk::Destructive));
            assert!(policy.needs_confirmation(Risk::Sensitive));
            assert!(!policy.needs_confirmation(Risk::Read));
        }
        assert!(SitePolicy::default_for(Environment::Production).needs_confirmation(Risk::Change));
        assert!(!SitePolicy::default_for(Environment::Staging).needs_confirmation(Risk::Change));
    }
}
