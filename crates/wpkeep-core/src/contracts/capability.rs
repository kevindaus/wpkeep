use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::{AdapterKind, CapabilityId, Result, SiteId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityState {
    /// Checked and working.
    Supported,
    /// This setup can never do it.
    Unsupported,
    /// Should work, but not at the moment.
    Unavailable,
    /// Possible, but this account may not.
    Denied,
    /// Not checked yet.
    Unverified,
}

impl CapabilityState {
    /// Lower is better. A site takes the best state that any adapter reports.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Supported => 0,
            Self::Unverified => 1,
            Self::Unavailable => 2,
            Self::Denied => 3,
            Self::Unsupported => 4,
        }
    }
}

/// What one adapter found out about one capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityReport {
    pub capability: CapabilityId,
    pub adapter: AdapterKind,
    pub state: CapabilityState,
    /// Written for the user. Explains any state other than supported.
    pub reason: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
}

/// Every adapter's reports for one site.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySet {
    reports: BTreeMap<CapabilityId, BTreeMap<AdapterKind, CapabilityReport>>,
}

impl CapabilitySet {
    /// Replaces what the same adapter said before about the same capability.
    pub fn record(&mut self, report: CapabilityReport) {
        self.reports
            .entry(report.capability.clone())
            .or_default()
            .insert(report.adapter.clone(), report);
    }

    #[must_use]
    pub fn state(&self, capability: &CapabilityId) -> CapabilityState {
        self.reports_for(capability)
            .map(|report| report.state)
            .min_by_key(|state| state.rank())
            .unwrap_or(CapabilityState::Unverified)
    }

    #[must_use]
    pub fn state_for(&self, capability: &CapabilityId, adapter: &AdapterKind) -> CapabilityState {
        self.reports
            .get(capability)
            .and_then(|reports| reports.get(adapter))
            .map_or(CapabilityState::Unverified, |report| report.state)
    }

    pub fn reports_for(
        &self,
        capability: &CapabilityId,
    ) -> impl Iterator<Item = &CapabilityReport> {
        self.reports
            .get(capability)
            .into_iter()
            .flat_map(BTreeMap::values)
    }

    pub fn capabilities(&self) -> impl Iterator<Item = &CapabilityId> {
        self.reports.keys()
    }
}

#[async_trait]
pub trait CapabilityService: Send + Sync {
    /// What is known now. Never waits for the network.
    fn get(&self, site: SiteId) -> CapabilitySet;

    /// Asks the site again. On failure, earlier reports stay in place.
    async fn refresh(&self, site: SiteId) -> Result<CapabilitySet>;

    /// Forgets what is known, for example after a credential changes.
    fn invalidate(&self, site: SiteId);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(adapter: AdapterKind, state: CapabilityState) -> CapabilityReport {
        CapabilityReport {
            capability: CapabilityId::from_static("plugins.list"),
            adapter,
            state,
            reason: None,
            checked_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_site_takes_the_best_state_any_adapter_reports() {
        let capability = CapabilityId::from_static("plugins.list");
        let mut set = CapabilitySet::default();
        assert_eq!(set.state(&capability), CapabilityState::Unverified);

        set.record(report(AdapterKind::SFTP, CapabilityState::Unsupported));
        assert_eq!(set.state(&capability), CapabilityState::Unsupported);
        set.record(report(AdapterKind::SSH, CapabilityState::Denied));
        assert_eq!(set.state(&capability), CapabilityState::Denied);
        set.record(report(AdapterKind::AGENT, CapabilityState::Supported));
        assert_eq!(set.state(&capability), CapabilityState::Supported);

        set.record(report(AdapterKind::AGENT, CapabilityState::Unavailable));
        assert_eq!(set.state(&capability), CapabilityState::Unavailable);
        assert_eq!(
            set.state_for(&capability, &AdapterKind::SSH),
            CapabilityState::Denied
        );
    }
}
