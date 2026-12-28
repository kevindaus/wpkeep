use std::sync::{Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    ConnectionProfile, ErrorCode, ProfileId, Result, Site, SiteId, SiteStore, WpKeepError,
};

#[derive(Default)]
struct State {
    sites: Vec<Site>,
    profiles: Vec<ConnectionProfile>,
    broken: bool,
}

/// Keeps sites in memory. Giving it to a second manager imitates a restart.
#[derive(Default)]
pub struct FakeStore {
    state: Mutex<State>,
}

impl FakeStore {
    /// Makes every write fail, as a full disk would.
    pub fn set_broken(&self, broken: bool) {
        self.state().broken = broken;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut State)) -> Result<()> {
        let mut state = self.state();
        if state.broken {
            return Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "The disk is full.",
            ));
        }
        change(&mut state);
        Ok(())
    }
}

#[async_trait]
impl SiteStore for FakeStore {
    async fn save_site(&self, site: &Site) -> Result<()> {
        self.change(|state| {
            state.sites.retain(|other| other.id != site.id);
            state.sites.push(site.clone());
        })
    }

    async fn sites(&self) -> Result<Vec<Site>> {
        Ok(self.state().sites.clone())
    }

    async fn delete_site(&self, site: SiteId) -> Result<()> {
        self.change(|state| {
            state.sites.retain(|other| other.id != site);
            state.profiles.retain(|profile| profile.site_id != site);
        })
    }

    async fn save_profile(&self, profile: &ConnectionProfile) -> Result<()> {
        self.change(|state| {
            state.profiles.retain(|other| other.id != profile.id);
            state.profiles.push(profile.clone());
        })
    }

    async fn profiles(&self, site: SiteId) -> Result<Vec<ConnectionProfile>> {
        let mut profiles = self.state().profiles.clone();
        profiles.retain(|profile| profile.site_id == site);
        Ok(profiles)
    }

    async fn delete_profile(&self, profile: ProfileId) -> Result<()> {
        self.change(|state| state.profiles.retain(|other| other.id != profile))
    }
}
