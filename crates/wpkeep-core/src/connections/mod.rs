//! Registered sites and their connections.
//!
//! Every change goes through one writer at a time: it is stored first, and
//! only then shown in memory. Nothing waits for a site while holding a lock.

mod host_keys;
mod identity;
mod labels;
mod link;
mod log;
mod status;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

pub use host_keys::HostKeys;
pub use identity::is_same_site;
pub use link::Session;
use link::{Link, stopped};
use log::Log;
pub use log::{LogKind, LogLine};
use status::site_status;

use crate::contracts::{
    Adapter, AdapterKind, Authentication, ConnectionProfile, ConnectionStatus, CredentialKind,
    CredentialRef, CredentialStore, Environment, ErrorCode, InstallationIdentity, OperationId,
    ProfileId, ProfileState, Purpose, Result, SecretBytes, Site, SiteId, SitePolicy, SiteStore,
    WpKeepError,
};

const LONGEST_NAME: usize = 100;

/// What the user can fill in about a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteDetails {
    pub name: String,
    pub url: String,
    pub environment: Environment,
    pub linked_site: Option<SiteId>,
    pub category: Option<String>,
    pub tags: Vec<String>,
}

/// A site as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteSnapshot {
    pub site: Site,
    pub status: ConnectionStatus,
    pub profiles: Vec<ConnectionProfile>,
    /// Why connections last failed, as far as WPKeep still knows.
    pub problems: HashMap<ProfileId, String>,
}

/// A site that answers where another one is expected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherSite {
    /// Names this exact finding, so that nothing else is accepted.
    pub finding: Uuid,
    pub known: InstallationIdentity,
    pub found: InstallationIdentity,
}

/// The parts that a [`ConnectionManager`] works with.
pub struct Services {
    pub store: Arc<dyn SiteStore>,
    pub credentials: Arc<dyn CredentialStore>,
    pub authentication: Arc<dyn Authentication>,
    pub adapters: Vec<Arc<dyn Adapter>>,
}

/// Owns every site, profile and session. Dropping it stops all connections.
pub struct ConnectionManager {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<dyn SiteStore>,
    credentials: Arc<dyn CredentialStore>,
    authentication: Arc<dyn Authentication>,
    adapters: BTreeMap<AdapterKind, Arc<dyn Adapter>>,
    entries: Mutex<HashMap<SiteId, Entry>>,
    /// Held while something is changed and stored.
    writing: tokio::sync::Mutex<()>,
    /// Stops two sites from each making a key.
    making_key: tokio::sync::Mutex<()>,
    changes: broadcast::Sender<SiteId>,
    shutdown: CancellationToken,
}

struct Entry {
    site: Site,
    slots: Vec<Slot>,
}

struct Slot {
    profile: ConnectionProfile,
    link: Link,
    problem: Option<String>,
    /// Waits for the user, who decides whether this is the right site.
    other: Option<OtherSite>,
    /// For setting up a key. Only ever kept here.
    password: Option<Arc<SecretBytes>>,
    log: Log,
}

impl Slot {
    fn new(profile: ConnectionProfile) -> Self {
        Self {
            profile,
            link: Link::default(),
            problem: None,
            other: None,
            password: None,
            log: Log::default(),
        }
    }
}

impl Drop for ConnectionManager {
    fn drop(&mut self) {
        self.inner.shutdown.cancel();
    }
}

impl ConnectionManager {
    /// Reads the stored sites. Nothing connects until the user asks for it.
    pub async fn load(services: Services) -> Result<Self> {
        let mut adapters = BTreeMap::new();
        for adapter in services.adapters {
            if adapters.insert(adapter.kind(), adapter).is_some() {
                return Err(invalid("Two adapters have the same name."));
            }
        }

        let mut entries = HashMap::new();
        for site in services.store.sites().await? {
            let mut slots = Vec::new();
            for mut profile in services.store.profiles(site.id).await? {
                // Whether it worked last time says nothing about now.
                if profile.state != ProfileState::ActionNeeded {
                    profile.state = ProfileState::Unverified;
                }
                slots.push(Slot::new(profile));
            }
            entries.insert(site.id, Entry { site, slots });
        }

        Ok(Self {
            inner: Arc::new(Inner {
                store: services.store,
                credentials: services.credentials,
                authentication: services.authentication,
                adapters,
                entries: Mutex::new(entries),
                writing: tokio::sync::Mutex::new(()),
                making_key: tokio::sync::Mutex::new(()),
                changes: broadcast::channel(256).0,
                shutdown: CancellationToken::new(),
            }),
        })
    }

    /// Connects a site that the user opened, unless it is paused. Leaves out
    /// profiles that work already, and those that wait for the user, because
    /// repeating a rejected login could lock the account.
    pub fn connect(&self, site: SiteId) {
        self.inner.start_where(|of, profile| {
            of == site
                && match profile.state {
                    ProfileState::Ok => false,
                    ProfileState::ActionNeeded => waits_for_vault(profile),
                    _ => true,
                }
        });
    }

    /// Closes what is open to a site. Whoever uses it next connects again. A
    /// running operation is allowed to finish.
    pub fn disconnect(&self, site: SiteId) {
        self.inner.stop_site(site);
    }

    /// Tries again where the only problem was the locked vault.
    pub fn vault_unlocked(&self) {
        self.inner
            .start_where(|_, profile| waits_for_vault(profile));
    }

    /// Names each site whose status or details changed.
    #[must_use]
    pub fn changes(&self) -> broadcast::Receiver<SiteId> {
        self.inner.changes.subscribe()
    }

    /// Every site, ordered by name.
    #[must_use]
    pub fn sites(&self) -> Vec<SiteSnapshot> {
        let mut sites: Vec<_> = self.inner.lock().values().map(Entry::snapshot).collect();
        sites.sort_by_cached_key(|snapshot| (snapshot.site.name.to_lowercase(), snapshot.site.id));
        sites
    }

    pub fn site(&self, site: SiteId) -> Result<SiteSnapshot> {
        self.inner
            .with_entry(site, |entry| entry.snapshot())
            .ok_or_else(no_site)
    }

    pub async fn add_site(&self, details: SiteDetails) -> Result<Site> {
        let _writing = self.inner.writing.lock().await;
        let id = SiteId::random();
        let site = Site {
            id,
            policy: SitePolicy::default_for(details.environment),
            identity: None,
            adapter_order: vec![AdapterKind::SSH, AdapterKind::AGENT, AdapterKind::SFTP],
            paused: false,
            name: site_name(&details.name)?,
            url: site_address(&details.url)?,
            environment: details.environment,
            linked_site: details.linked_site,
            category: self.inner.category(id, details.category)?,
            tags: labels::tags(details.tags)?,
        };
        self.inner.check_link(site.id, site.linked_site)?;
        self.inner.store.save_site(&site).await?;
        self.inner.lock().insert(
            site.id,
            Entry {
                site: site.clone(),
                slots: Vec::new(),
            },
        );
        self.inner.announce_site(site.id);
        Ok(site)
    }

    pub async fn update_site(&self, id: SiteId, details: SiteDetails) -> Result<Site> {
        let _writing = self.inner.writing.lock().await;
        let mut site = self.site(id)?.site;
        self.inner.check_link(id, details.linked_site)?;
        site.name = site_name(&details.name)?;
        site.url = site_address(&details.url)?;
        site.linked_site = details.linked_site;
        site.category = self.inner.category(id, details.category)?;
        site.tags = labels::tags(details.tags)?;
        // A site that becomes production gets production's protection.
        if details.environment != site.environment {
            site.policy.confirm_every_change |=
                SitePolicy::default_for(details.environment).confirm_every_change;
            site.environment = details.environment;
        }
        self.inner.save_site(site.clone()).await?;
        Ok(site)
    }

    /// Stops connecting to a site, or starts again. A running operation is
    /// allowed to finish.
    pub async fn set_paused(&self, id: SiteId, paused: bool) -> Result<()> {
        {
            let _writing = self.inner.writing.lock().await;
            let mut site = self.site(id)?.site;
            if site.paused == paused {
                return Ok(());
            }
            site.paused = paused;
            self.inner.save_site(site).await?;
            if paused {
                self.inner.stop_site(id);
            }
        }
        if !paused {
            self.inner.start_where(|site, profile| {
                site == id
                    && (profile.state != ProfileState::ActionNeeded || waits_for_vault(profile))
            });
        }
        Ok(())
    }

    /// Deletes the site with its profiles, credentials and vault key. Nothing
    /// on the site itself changes.
    pub async fn remove_site(&self, id: SiteId) -> Result<()> {
        let _writing = self.inner.writing.lock().await;
        self.site(id)?;
        // If the vault refuses, the site stays, and removing it again works.
        self.inner.credentials.remove_site(id).await?;
        self.inner.store.delete_site(id).await?;
        self.inner.stop_site(id);
        let mut entries = self.inner.lock();
        entries.remove(&id);
        for entry in entries.values_mut() {
            if entry.site.linked_site == Some(id) {
                entry.site.linked_site = None;
            }
        }
        drop(entries);
        self.inner.announce_site(id);
        Ok(())
    }

    /// Adds a way to reach a site. A site has at most one of each kind.
    pub async fn add_profile(
        &self,
        site: SiteId,
        kind: AdapterKind,
        settings: BTreeMap<String, String>,
    ) -> Result<ConnectionProfile> {
        let _writing = self.inner.writing.lock().await;
        self.inner.adapter(&kind)?.check_settings(&settings)?;
        if self.site(site)?.profiles.iter().any(|p| p.kind == kind) {
            return Err(invalid("This site already has a connection of this kind."));
        }
        let profile = ConnectionProfile {
            id: ProfileId::random(),
            site_id: site,
            kind,
            enabled: true,
            credential: None,
            settings,
            state: ProfileState::Unverified,
            last_error: None,
            last_checked_at: None,
        };
        self.inner.store.save_profile(&profile).await?;
        self.inner.with_entry(site, |entry| {
            entry.slots.push(Slot::new(profile.clone()));
        });
        self.inner.announce_site(site);
        Ok(profile)
    }

    /// Changes how a site is reached, then checks it again.
    pub async fn update_profile(
        &self,
        id: ProfileId,
        settings: BTreeMap<String, String>,
        enabled: bool,
    ) -> Result<()> {
        {
            let _writing = self.inner.writing.lock().await;
            let (_, profile) = self.inner.profile(id)?;
            if settings != profile.settings {
                self.inner
                    .adapter(&profile.kind)?
                    .check_settings(&settings)?;
            }
            self.inner
                .change_profile(id, |profile| {
                    profile.settings = settings;
                    profile.enabled = enabled;
                })
                .await?;
        }
        self.inner.start(id);
        Ok(())
    }

    pub async fn remove_profile(&self, id: ProfileId) -> Result<()> {
        let _writing = self.inner.writing.lock().await;
        let (site, profile) = self.inner.profile(id)?;
        if let Some(credential) = profile.credential {
            forget_missing(self.inner.credentials.remove(site.id, credential).await)?;
        }
        self.inner.store.delete_profile(id).await?;
        self.inner.with_entry(site.id, |entry| {
            entry.slots.retain_mut(|slot| {
                let keep = slot.profile.id != id;
                if !keep {
                    slot.link.stop();
                }
                keep
            });
        });
        self.inner.announce_site(site.id);
        Ok(())
    }

    /// Saves a credential for a profile, or replaces it, then connects.
    pub async fn set_credential(
        &self,
        id: ProfileId,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<()> {
        {
            let _writing = self.inner.writing.lock().await;
            let (site, profile) = self.inner.profile(id)?;
            let credential = self
                .inner
                .store_secret(site.id, profile.credential, kind, secret)
                .await?;
            let saved = self
                .inner
                .change_profile(id, |profile| profile.credential = Some(credential))
                .await;
            self.inner
                .undo_unless_saved(&saved, &profile, credential)
                .await;
            saved?;
        }
        self.inner.start(id);
        Ok(())
    }

    /// Adds another kind of connection that logs in as `from` does. It gets its
    /// own copy of the login, so that each works without the other.
    pub async fn add_with_same_login(
        &self,
        from: ProfileId,
        kind: AdapterKind,
        settings: BTreeMap<String, String>,
    ) -> Result<ConnectionProfile> {
        let from = self.profile(from)?;
        let credential = from.credential.ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::CredentialNotFound,
                "This connection has no login to copy.",
            )
        })?;
        let purpose = Purpose {
            site_id: from.site_id,
            profile_id: from.id,
            adapter: from.kind,
        };
        let login = self
            .inner
            .authentication
            .lease(credential, &purpose)
            .await?;
        let added = self.add_profile(from.site_id, kind, settings).await?;
        self.set_credential(added.id, login.kind, login.secret)
            .await?;
        self.profile(added.id)
    }

    /// Gives a profile another credential, which is stored already, together
    /// with other settings. With `identity`, the user agreed that this is the
    /// site. Deletes the old credential. Doesn't connect.
    pub async fn repoint(
        &self,
        id: ProfileId,
        credential: CredentialRef,
        settings: BTreeMap<String, String>,
        identity: Option<InstallationIdentity>,
    ) -> Result<()> {
        {
            let _writing = self.inner.writing.lock().await;
            let (mut site, profile) = self.inner.profile(id)?;
            self.inner
                .adapter(&profile.kind)?
                .check_settings(&settings)?;
            if identity.is_some() {
                site.identity = identity;
                self.inner.save_site(site.clone()).await?;
            }
            self.inner
                .change_profile(id, |profile| {
                    profile.credential = Some(credential);
                    profile.settings = settings;
                })
                .await?;
            if let Some(old) = profile.credential.filter(|old| *old != credential)
                && let Err(error) = self.inner.credentials.remove(site.id, old).await
            {
                // It is of no use to anyone now.
                tracing::warn!(code = ?error.code, "an old credential could not be deleted");
            }
        }
        Ok(())
    }

    /// Stores settings that don't change how the site is reached, so that an
    /// open connection stays open.
    pub async fn note_settings(
        &self,
        id: ProfileId,
        settings: BTreeMap<String, String>,
    ) -> Result<()> {
        let _writing = self.inner.writing.lock().await;
        let (_, mut profile) = self.inner.profile(id)?;
        self.inner
            .adapter(&profile.kind)?
            .check_settings(&settings)?;
        profile.settings.clone_from(&settings);
        self.inner.store.save_profile(&profile).await?;
        self.inner
            .with_slot(id, |slot| slot.profile.settings = settings);
        Ok(())
    }

    /// Sets up WPKeep's own key on the server, with a password that is used for
    /// this and never stored. It waits in memory while the user checks the
    /// server's fingerprint, and is forgotten when the login is refused.
    pub async fn set_up_key(&self, id: ProfileId, password: SecretBytes) -> Result<()> {
        {
            let _writing = self.inner.writing.lock().await;
            self.inner.change_profile(id, |_| {}).await?;
            self.inner
                .with_slot(id, |slot| slot.password = Some(Arc::new(password)));
        }
        self.inner.start(id);
        Ok(())
    }

    /// The connection stops working until a new credential is saved.
    pub async fn delete_credential(&self, id: ProfileId) -> Result<()> {
        let _writing = self.inner.writing.lock().await;
        let (site, profile) = self.inner.profile(id)?;
        let Some(credential) = profile.credential else {
            return Ok(());
        };
        forget_missing(self.inner.credentials.remove(site.id, credential).await)?;
        self.inner
            .change_profile(id, |profile| profile.credential = None)
            .await
    }

    /// The kinds of connection that can be added.
    pub fn kinds(&self) -> impl Iterator<Item = &AdapterKind> {
        self.inner.adapters.keys()
    }

    pub fn profile(&self, id: ProfileId) -> Result<ConnectionProfile> {
        Ok(self.inner.profile(id)?.1)
    }

    /// What connecting did since the app started, oldest first.
    pub fn log(&self, id: ProfileId) -> Result<Vec<LogLine>> {
        self.inner
            .with_slot(id, |slot| slot.log.lines())
            .ok_or_else(no_profile)
    }

    /// Tries again where a server's key was the only problem. Without the
    /// right key, WPKeep sends no login, so this is always harmless.
    pub fn server_accepted(&self) {
        self.inner.start_where(|_, profile| {
            matches!(
                profile.last_error,
                Some(ErrorCode::HostKeyUnknown | ErrorCode::HostKeyChanged)
            )
        });
    }

    /// The unexpected site that a profile last reached, if any.
    #[must_use]
    pub fn other_site(&self, id: ProfileId) -> Option<OtherSite> {
        self.inner.with_slot(id, |slot| slot.other.clone())?
    }

    /// Takes the site that answered as the right one from now on. The site's
    /// other connections are checked against it again.
    pub async fn accept_other_site(&self, id: ProfileId, finding: Uuid) -> Result<()> {
        let site = {
            let _writing = self.inner.writing.lock().await;
            let other = self
                .other_site(id)
                .filter(|other| other.finding == finding)
                .ok_or_else(|| {
                    invalid("The site that answers is no longer the one shown. Test the connection again.")
                })?;
            let (mut site, _) = self.inner.profile(id)?;
            site.identity = Some(other.found);
            let id = site.id;
            self.inner.save_site(site).await?;
            self.inner.with_entry(id, |entry| {
                for slot in &mut entry.slots {
                    slot.other = None;
                }
            });
            id
        };
        tracing::info!(%site, "the user accepted a different installation");
        self.inner.start_where(|of, profile| {
            of == site
                && (profile.state != ProfileState::ActionNeeded
                    || profile.last_error == Some(ErrorCode::IdentityMismatch))
        });
        Ok(())
    }

    /// Connects again from the beginning, and returns the first result. After
    /// a network problem, WPKeep keeps trying in the background.
    pub async fn test_profile(&self, id: ProfileId) -> Result<()> {
        self.inner.check_usable(id)?;
        let task = self.inner.start(id).ok_or_else(stopped)?;
        task.result_after(0).await
    }

    /// An open session for a profile. It connects if needed. With `max_age`,
    /// it first checks a connection that was last checked longer ago.
    pub async fn session(&self, id: ProfileId, max_age: Option<Duration>) -> Result<Arc<Session>> {
        self.inner.check_usable(id)?;
        let (open, checked, profile) = self
            .inner
            .with_slot(id, |slot| {
                (
                    slot.link.session.clone(),
                    slot.link.checked,
                    slot.profile.clone(),
                )
            })
            .ok_or_else(no_profile)?;

        if let Some(session) = open {
            let too_old = max_age
                .is_some_and(|limit| checked.is_none_or(|checked| checked.elapsed() > limit));
            if too_old {
                self.inner.recheck(id, &session).await?;
            }
            return Ok(session);
        }
        if let (ProfileState::ActionNeeded, Some(code)) = (profile.state, profile.last_error) {
            return Err(WpKeepError::harmless(
                code,
                "This connection needs your attention before it can be used.",
            ));
        }
        self.inner.next_attempt(id).await?;
        self.inner
            .with_slot(id, |slot| slot.link.session.clone())
            .flatten()
            .ok_or_else(stopped)
    }

    /// Every connection of a site that is open now.
    #[must_use]
    pub fn open_sessions(&self, site: SiteId) -> Vec<Arc<Session>> {
        self.inner
            .with_entry(site, |entry| {
                entry
                    .slots
                    .iter()
                    .filter_map(|slot| slot.link.session.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether an adapter of this kind has a handler for the operation.
    #[must_use]
    pub fn handles(&self, kind: &AdapterKind, operation: &OperationId) -> bool {
        self.inner
            .adapters
            .get(kind)
            .is_some_and(|adapter| adapter.handles().contains(operation))
    }

    /// Tells the manager that an operation failed, in case the connection is
    /// to blame. Other failures are ignored.
    pub async fn report_failure(&self, id: ProfileId, session: &Arc<Session>, error: &WpKeepError) {
        self.inner.connection_failed(id, session, error).await;
    }
}

impl Entry {
    fn snapshot(&self) -> SiteSnapshot {
        SiteSnapshot {
            site: self.site.clone(),
            status: site_status(
                self.site.paused,
                self.slots
                    .iter()
                    .map(|slot| (&slot.profile, slot.link.trying)),
            ),
            profiles: self.slots.iter().map(|slot| slot.profile.clone()).collect(),
            problems: self
                .slots
                .iter()
                .filter_map(|slot| Some((slot.profile.id, slot.problem.clone()?)))
                .collect(),
        }
    }
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SiteId, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with_entry<T>(&self, site: SiteId, work: impl FnOnce(&mut Entry) -> T) -> Option<T> {
        self.lock().get_mut(&site).map(work)
    }

    fn with_slot<T>(&self, profile: ProfileId, work: impl FnOnce(&mut Slot) -> T) -> Option<T> {
        self.lock()
            .values_mut()
            .flat_map(|entry| &mut entry.slots)
            .find(|slot| slot.profile.id == profile)
            .map(work)
    }

    fn profile(&self, id: ProfileId) -> Result<(Site, ConnectionProfile)> {
        self.lock()
            .values()
            .find_map(|entry| {
                let slot = entry.slots.iter().find(|slot| slot.profile.id == id)?;
                Some((entry.site.clone(), slot.profile.clone()))
            })
            .ok_or_else(no_profile)
    }

    fn adapter(&self, kind: &AdapterKind) -> Result<Arc<dyn Adapter>> {
        self.adapters.get(kind).cloned().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::NoAdapter,
                "This version of WPKeep can't use this kind of connection.",
            )
        })
    }

    fn check_usable(&self, profile: ProfileId) -> Result<()> {
        let (site, profile) = self.profile(profile)?;
        if site.paused {
            return Err(WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "This site is paused.",
            ));
        }
        if !profile.enabled {
            return Err(WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "This connection is turned off.",
            ));
        }
        Ok(())
    }

    /// Keeps the spelling that other sites already use, so that "Clients" and
    /// "clients" stay one category.
    fn category(&self, site: SiteId, category: Option<String>) -> Result<Option<String>> {
        let Some(category) = labels::category(category)? else {
            return Ok(None);
        };
        let wanted = category.to_lowercase();
        let known = self
            .lock()
            .values()
            .filter(|entry| entry.site.id != site)
            .filter_map(|entry| entry.site.category.clone())
            .find(|known| known.to_lowercase() == wanted);
        Ok(Some(known.unwrap_or(category)))
    }

    fn check_link(&self, site: SiteId, linked: Option<SiteId>) -> Result<()> {
        match linked {
            Some(linked) if linked == site => Err(invalid("A site can't be linked to itself.")),
            Some(linked) if !self.lock().contains_key(&linked) => Err(no_site()),
            _ => Ok(()),
        }
    }

    fn start_where(self: &Arc<Self>, wanted: impl Fn(SiteId, &ConnectionProfile) -> bool) {
        let profiles: Vec<_> = self
            .lock()
            .values()
            .filter(|entry| !entry.site.paused)
            .flat_map(|entry| entry.slots.iter().map(|slot| (entry.site.id, slot)))
            .filter(|(site, slot)| slot.profile.enabled && wanted(*site, &slot.profile))
            .map(|(_, slot)| slot.profile.id)
            .collect();
        for profile in profiles {
            self.start(profile);
        }
    }

    fn stop_site(&self, site: SiteId) {
        self.with_entry(site, |entry| {
            for slot in &mut entry.slots {
                slot.link.stop();
            }
        });
        self.announce_site(site);
    }

    /// The caller must hold `writing`.
    async fn save_site(&self, site: Site) -> Result<()> {
        self.store.save_site(&site).await?;
        let id = site.id;
        self.with_entry(id, |entry| entry.site = site);
        self.announce_site(id);
        Ok(())
    }

    /// Stores a change to a profile and drops its session, which used the old
    /// details. The caller must hold `writing`.
    async fn change_profile(
        &self,
        id: ProfileId,
        change: impl FnOnce(&mut ConnectionProfile),
    ) -> Result<()> {
        let (_, mut profile) = self.profile(id)?;
        change(&mut profile);
        profile.state = ProfileState::Unverified;
        profile.last_error = None;
        self.store.save_profile(&profile).await?;
        self.with_slot(id, |slot| {
            slot.link.stop();
            slot.profile = profile;
            slot.problem = None;
            slot.other = None;
            // It was meant for the old details.
            slot.password = None;
        });
        self.announce(id);
        Ok(())
    }

    /// Stores a secret in the place of `existing`, or in a new place if there
    /// is none or it was lost. Returns the place.
    async fn store_secret(
        &self,
        site: SiteId,
        existing: Option<CredentialRef>,
        kind: CredentialKind,
        secret: SecretBytes,
    ) -> Result<CredentialRef> {
        if let Some(existing) = existing {
            let replaced = self
                .credentials
                .replace(site, existing, kind, secret_copy(&secret))
                .await;
            match replaced {
                Err(error) if error.code == ErrorCode::CredentialNotFound => {}
                other => return other.map(|()| existing),
            }
        }
        self.credentials.add(site, kind, secret).await
    }

    /// A new credential that no profile points at must not stay behind.
    async fn undo_unless_saved(
        &self,
        saved: &Result<()>,
        before: &ConnectionProfile,
        credential: CredentialRef,
    ) {
        if saved.is_err() && before.credential != Some(credential) {
            let _ = self.credentials.remove(before.site_id, credential).await;
        }
    }

    fn note(&self, profile: ProfileId, kind: LogKind, text: &str) {
        self.with_slot(profile, |slot| slot.log.add(kind, text));
        self.announce(profile);
    }

    fn announce(&self, profile: ProfileId) {
        if let Ok((site, _)) = self.profile(profile) {
            self.announce_site(site.id);
        }
    }

    fn announce_site(&self, site: SiteId) {
        // Fails only when nobody listens.
        let _ = self.changes.send(site);
    }
}

/// A locked vault stops WPKeep before it contacts the site, so trying again
/// is harmless.
fn waits_for_vault(profile: &ConnectionProfile) -> bool {
    matches!(
        profile.last_error,
        Some(ErrorCode::VaultLocked | ErrorCode::VaultUnavailable)
    )
}

fn secret_copy(secret: &SecretBytes) -> SecretBytes {
    SecretBytes::new(secret.expose().to_vec())
}

/// Something already gone counts as removed.
fn forget_missing(result: Result<()>) -> Result<()> {
    match result {
        Err(error) if error.code == ErrorCode::CredentialNotFound => Ok(()),
        other => other,
    }
}

fn site_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        Err(invalid("Enter a name for this site."))
    } else if name.chars().count() > LONGEST_NAME || name.chars().any(char::is_control) {
        Err(invalid("Use a shorter name without special characters."))
    } else {
        Ok(name.to_owned())
    }
}

fn site_address(address: &str) -> Result<String> {
    let url = Url::parse(address.trim())
        .map_err(|_| invalid("Enter a full address, such as https://example.com."))?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none() {
        return Err(invalid("The address must start with https:// or http://."));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "Remove the user name and password from the address.",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("Remove everything after ? or # from the address."));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn invalid(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}

fn no_site() -> WpKeepError {
    invalid("This site no longer exists.")
}

fn no_profile() -> WpKeepError {
    invalid("This connection no longer exists.")
}
