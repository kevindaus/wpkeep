use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    ConnectionProfile, ErrorCode, HostKey, HostKeyStore, OperationRun, ProfileId, Result, RunState,
    RunStore, ServerAddress, Site, SiteId, SiteStore, WpKeepError,
};

#[derive(Default)]
struct State {
    sites: Vec<Site>,
    profiles: Vec<ConnectionProfile>,
    runs: Vec<OperationRun>,
    host_keys: HashMap<ServerAddress, HostKey>,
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

#[async_trait]
impl RunStore for FakeStore {
    async fn save_run(&self, run: &OperationRun) -> Result<()> {
        self.change(|state| {
            state.runs.retain(|other| other.id != run.id);
            state.runs.push(run.clone());
        })
    }

    async fn mark_interrupted_runs(&self) -> Result<()> {
        self.change(|state| {
            for run in &mut state.runs {
                if run.state == RunState::Running {
                    run.state = RunState::OutcomeUnknown;
                }
            }
        })
    }

    async fn recent_runs(&self, limit: u32) -> Result<Vec<OperationRun>> {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        Ok(self
            .state()
            .runs
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect())
    }
}

#[async_trait]
impl HostKeyStore for FakeStore {
    async fn trusted_key(&self, server: &ServerAddress) -> Result<Option<HostKey>> {
        Ok(self.state().host_keys.get(server).cloned())
    }

    async fn trust_key(&self, server: &ServerAddress, key: &HostKey) -> Result<()> {
        self.change(|state| {
            state.host_keys.insert(server.clone(), key.clone());
        })
    }
}
