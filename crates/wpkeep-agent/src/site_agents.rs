//! The agents of the sites in WPKeep: adding one, and looking after it.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use time::OffsetDateTime;
use tokio::{
    sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock},
    time::Instant,
};
use wpkeep_core::{
    connections::{ConnectionManager, Session, is_same_site},
    contracts::{
        AdapterKind, AgentBundle, Authentication, ConnectionProfile, CredentialKind, CredentialRef,
        CredentialStore, Effect, ErrorCode, InstallMethod, InstallReceipt, InstallationIdentity,
        ProfileId, ProfileState, Purpose, Result, RunContext, RunId, Signer, SiteId, Verification,
        WpKeepError,
    },
};

use crate::{AgentClient, AgentPlace, AgentRelease, PairedSite, new_agent, new_key, settings};

const LIMIT: Duration = Duration::from_secs(60);
/// Longer, because it uploads the files.
const INSTALL_LIMIT: Duration = Duration::from_secs(120);
/// Such as for a site that is down.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);
/// SSH comes first, because it also finds what the agent keeps outside the
/// site's folder.
const WITH_FILES: [AdapterKind; 2] = [AdapterKind::SSH, AdapterKind::SFTP];
const NEW_KEY_AFTER: Duration = Duration::from_secs(90 * 24 * 60 * 60);

pub struct SiteAgents {
    client: AgentClient,
    connections: Arc<ConnectionManager>,
    credentials: Arc<dyn CredentialStore>,
    authentication: Arc<dyn Authentication>,
    /// The version of the agent that comes with this copy of WPKeep, if its
    /// maker signed it.
    release: Option<AgentRelease>,
    /// What new agents said about their sites. The user has to agree.
    found: Mutex<HashMap<ProfileId, PairedSite>>,
    /// Held while a site's agent is in use, and taken whole to change it.
    using: Mutex<HashMap<SiteId, Arc<RwLock<()>>>>,
    /// When replacing the key of a site last began.
    tried: Mutex<HashMap<SiteId, Instant>>,
}

/// What a new agent says about its site.
#[derive(Clone, Debug)]
pub struct FoundSite {
    pub site: PairedSite,
    /// The address of the site that WPKeep knows, if the agent is on another
    /// one.
    pub instead_of: Option<String>,
}

/// An agent that is in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAbout {
    pub address: String,
    pub folder: String,
    pub version: String,
    /// The newer version that this copy of WPKeep can give it.
    pub update: Option<String>,
}

/// How removing an agent went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub folder: String,
    /// If not, the user has to delete the folder.
    pub is_gone: bool,
    /// A folder beside the website that the agent may have kept its key in.
    /// Without the agent it is worthless, and WPKeep couldn't look there.
    pub may_be_left: Option<String>,
}

impl SiteAgents {
    #[must_use]
    pub fn new(
        client: AgentClient,
        connections: Arc<ConnectionManager>,
        credentials: Arc<dyn CredentialStore>,
        authentication: Arc<dyn Authentication>,
        release: Option<AgentRelease>,
    ) -> Self {
        Self {
            client,
            connections,
            credentials,
            authentication,
            release,
            found: Mutex::default(),
            using: Mutex::default(),
            tried: Mutex::default(),
        }
    }

    /// Makes a new agent for a site, to be put into the folder of WordPress.
    /// `address` is the web address of that folder. An agent that was made
    /// before and never paired is forgotten.
    pub async fn make(&self, site: SiteId, address: &str) -> Result<AgentBundle> {
        self.prepare(site, address).await.map(|(_, bundle)| bundle)
    }

    /// The same, and puts it there over the site's SSH or SFTP connection.
    pub async fn install(&self, site: SiteId, address: &str) -> Result<()> {
        let session = self.session_for_files(site).await?;
        let installer = session
            .installer()
            .ok_or_else(|| invalid("This connection can't upload the agent."))?;
        let context = context(INSTALL_LIMIT);
        let (profile, bundle) = self.prepare(site, address).await?;
        let installed = async {
            let receipt = installer.install(&bundle, &context).await?;
            match installer.verify(&receipt, &context).await {
                Ok(Verification::Hashes(found)) if is_complete(&bundle, &found) => Ok(()),
                other => {
                    installer.uninstall(&receipt, &context).await?;
                    Err(other.err().unwrap_or_else(|| {
                        WpKeepError::harmless(
                            ErrorCode::FilesystemError,
                            "The agent's files didn't arrive unchanged. Try again.",
                        )
                    }))
                }
            }
        }
        .await;
        if installed.is_err() {
            self.connections.remove_profile(profile).await?;
        }
        installed
    }

    /// Asks a new agent which site it is on.
    pub async fn check(&self, id: ProfileId) -> Result<FoundSite> {
        let profile = self.agent(id)?;
        let place = settings::place(&profile.settings)?;
        let signer = self.signer(&profile, profile.credential).await?;
        let site = self
            .client
            .begin_pairing(&place, signer.as_ref(), &context(LIMIT))
            .await?;
        let known = self.connections.site(profile.site_id)?.site.identity;
        let instead_of = known
            .filter(|known| !known.home_url.is_empty() && !is_same_site(known, &site.identity))
            .map(|known| known.home_url);
        self.found().insert(id, site.clone());
        Ok(FoundSite { site, instead_of })
    }

    /// The user agreed to the site that [`Self::check`] found last.
    pub async fn confirm(&self, id: ProfileId) -> Result<()> {
        let profile = self.agent(id)?;
        let found = self
            .found()
            .get(&id)
            .cloned()
            .ok_or_else(|| invalid("Check the agent again first."))?;
        let signer = self.signer(&profile, profile.credential).await?;
        self.client
            .confirm_pairing(&found.settings, signer.as_ref(), &context(LIMIT))
            .await?;
        let mut settings = found.settings;
        if let Some(made) = profile.settings.get(settings::MADE) {
            settings.insert(settings::MADE.to_owned(), made.clone());
        }
        let credential = profile.credential.ok_or_else(no_key)?;
        self.connections
            .repoint(id, credential, settings, Some(found.identity))
            .await?;
        self.found().remove(&id);
        // It is paired in any case. The connection says what is wrong.
        let _ = self.connections.test_profile(id).await;
        Ok(())
    }

    pub async fn about(&self, id: ProfileId) -> Result<AgentAbout> {
        let profile = self.agent(id)?;
        let _using = self.shared(profile.site_id).await;
        let place = settings::place(&profile.settings)?;
        let signer = self.signer(&profile, profile.credential).await?;
        let version = self
            .client
            .version(&profile.settings, signer.as_ref(), &context(LIMIT))
            .await?;
        Ok(AgentAbout {
            address: place.url().to_string(),
            folder: place.folder().to_owned(),
            update: self
                .release
                .as_ref()
                .filter(|release| release.is_newer_than(&version))
                .map(|release| release.version().to_owned()),
            version,
        })
    }

    /// Gives the agent the version that comes with this copy of WPKeep.
    pub async fn update(&self, id: ProfileId) -> Result<()> {
        let profile = self.agent(id)?;
        let _alone = self.alone(profile.site_id).await;
        let release = self.release.as_ref().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::UpdateFailed,
                "This copy of WPKeep has no signed agent.",
            )
        })?;
        let signer = self.signer(&profile, profile.credential).await?;
        self.client
            .update(
                &profile.settings,
                release,
                signer.as_ref(),
                &context(INSTALL_LIMIT),
            )
            .await?;
        // It may be able to do more now.
        self.connections.test_profile(id).await
    }

    /// The user agreed to the address and database that the site has now, so
    /// its agent has to go by them too. They must still be the ones shown.
    pub async fn accept_site(&self, id: ProfileId, shown: &InstallationIdentity) -> Result<()> {
        let profile = self.agent(id)?;
        let signer = self.signer(&profile, profile.credential).await?;
        let now = self
            .client
            .accept_site(&profile.settings, signer.as_ref(), &context(LIMIT))
            .await?;
        if is_same_site(shown, &now) {
            Ok(())
        } else {
            Err(WpKeepError::new(
                ErrorCode::IdentityMismatch,
                Effect::Complete,
                "The site that answers is no longer the one shown. Test the connection again.",
            ))
        }
    }

    /// The same after the user agreed to what another connection found. The
    /// agent may be out of reach, and then asks again later.
    pub async fn accept_too(&self, site: SiteId, shown: &InstallationIdentity) {
        let Ok(Some(profile)) = self.profile_of(site, &AdapterKind::AGENT) else {
            return;
        };
        if profile.settings.contains_key(settings::KEY)
            && let Err(error) = self.accept_site(profile.id, shown).await
        {
            tracing::warn!(%site, code = ?error.code, "an agent doesn't know its site's new address yet");
        }
    }

    /// Ends the agent's trust in WPKeep, and deletes it from the site as far
    /// as possible. If the agent can't be reached, this fails, unless `anyway`
    /// says that WPKeep should forget it all the same.
    pub async fn remove(&self, id: ProfileId, anyway: bool) -> Result<Removal> {
        let profile = self.agent(id)?;
        let _alone = self.alone(profile.site_id).await;
        let place = settings::place(&profile.settings)?;
        let context = context(LIMIT);
        let revoked = if profile.settings.contains_key(settings::KEY) {
            self.revoke(&profile, &context).await
        } else {
            // Nobody trusts it, and it switches itself off within a day.
            Ok(false)
        };
        let deleted = match revoked {
            Ok(true) => None,
            _ => self.delete_files(&profile, &place, &context).await,
        };
        let is_gone = matches!(revoked, Ok(true))
            || deleted.is_some()
            || self
                .client
                .is_gone(&place, &context)
                .await
                .unwrap_or_default();
        if !is_gone && !anyway {
            revoked?;
        }
        self.connections.remove_profile(id).await?;
        self.found().remove(&id);
        Ok(Removal {
            folder: place.folder().to_owned(),
            is_gone,
            may_be_left: (deleted == Some(InstallMethod::Sftp))
                .then(|| format!("{}-private", place.folder())),
        })
    }

    /// Call this before using a site, and keep the answer until the end. It
    /// first replaces the key of the site's agent if that is 90 days old. If
    /// that fails, the site can be used all the same.
    pub async fn ready(&self, site: SiteId) -> OwnedRwLockReadGuard<()> {
        if self.is_time(site) {
            let _alone = self.alone(site).await;
            // Someone else may have done it meanwhile.
            if self.is_time(site) {
                self.tried
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(site, Instant::now());
                match self.renew_key(site).await {
                    Ok(()) => tracing::info!(%site, "an agent has a new key"),
                    Err(error) => {
                        tracing::warn!(%site, code = ?error.code, "an agent's key could not be replaced");
                    }
                }
            }
        }
        self.shared(site).await
    }

    fn is_time(&self, site: SiteId) -> bool {
        let Some(profile) = self.due(site, OffsetDateTime::now_utc()) else {
            return false;
        };
        let tried = self.tried.lock().unwrap_or_else(PoisonError::into_inner);
        profile.settings.contains_key(settings::NEXT)
            || tried
                .get(&site)
                .is_none_or(|tried| tried.elapsed() > TRY_AGAIN_AFTER)
    }

    async fn renew_key(&self, site: SiteId) -> Result<()> {
        let Some(profile) = self.due(site, OffsetDateTime::now_utc()) else {
            return Ok(());
        };
        let context = context(LIMIT);
        if let Some(next) = settings::parse::<CredentialRef>(&profile.settings, settings::NEXT)? {
            // WPKeep stopped in the middle, so this may be the right one now.
            let signer = self.signer(&profile, Some(next)).await?;
            let answer = self
                .client
                .version(&profile.settings, signer.as_ref(), &context)
                .await;
            return match answer {
                Ok(_) => self.take_key(&profile, next).await,
                Err(error) if error.code == ErrorCode::RequestRejected => {
                    let mut settings = profile.settings.clone();
                    settings.remove(settings::NEXT);
                    self.connections.note_settings(profile.id, settings).await?;
                    self.credentials.remove(site, next).await
                }
                Err(error) => Err(error),
            };
        }

        let key = new_key()?;
        let next = self
            .credentials
            .add(site, CredentialKind::AgentSigningKey, key.secret)
            .await?;
        let mut settings = profile.settings.clone();
        settings.insert(settings::NEXT.to_owned(), next.to_string());
        if let Err(error) = self.connections.note_settings(profile.id, settings).await {
            self.credentials.remove(site, next).await?;
            return Err(error);
        }
        let current = self.signer(&profile, profile.credential).await?;
        let new = self.signer(&profile, Some(next)).await?;
        self.client
            .replace_key(
                &profile.settings,
                current.as_ref(),
                new.as_ref(),
                &key.public,
                &context,
            )
            .await?;
        self.take_key(&profile, next).await
    }

    /// The agent of a site, if its key should be replaced or may have been.
    fn due(&self, site: SiteId, now: OffsetDateTime) -> Option<ConnectionProfile> {
        let profile = self.profile_of(site, &AdapterKind::AGENT).ok()??;
        let settings = &profile.settings;
        if !profile.enabled || !settings.contains_key(settings::KEY) {
            return None;
        }
        let is_unsure = settings.contains_key(settings::NEXT)
            && (profile.state == ProfileState::Ok
                || profile.last_error == Some(ErrorCode::RequestRejected));
        let made = settings::parse::<i64>(settings, settings::MADE).ok()??;
        let made = OffsetDateTime::from_unix_timestamp(made).ok()?;
        let is_old = profile.state == ProfileState::Ok && now - made > NEW_KEY_AFTER;
        (is_unsure || is_old).then_some(profile)
    }

    /// Leaves everything as if WPKeep had stopped right after this.
    #[cfg(test)]
    pub(crate) async fn replace_without_noting(
        &self,
        id: ProfileId,
        next: CredentialRef,
        public: &[u8; 32],
    ) -> Result<()> {
        let profile = self.agent(id)?;
        let current = self.signer(&profile, profile.credential).await?;
        let new = self.signer(&profile, Some(next)).await?;
        self.client
            .replace_key(
                &profile.settings,
                current.as_ref(),
                new.as_ref(),
                public,
                &context(LIMIT),
            )
            .await
    }

    async fn take_key(&self, profile: &ConnectionProfile, next: CredentialRef) -> Result<()> {
        let mut settings = profile.settings.clone();
        settings.remove(settings::NEXT);
        settings.insert(settings::MADE.to_owned(), now());
        self.connections
            .repoint(profile.id, next, settings, None)
            .await?;
        self.connections.test_profile(profile.id).await
    }

    async fn prepare(&self, site: SiteId, address: &str) -> Result<(ProfileId, AgentBundle)> {
        let existing = self.profile_of(site, &AdapterKind::AGENT)?;
        if existing
            .as_ref()
            .is_some_and(|profile| profile.settings.contains_key(settings::KEY))
        {
            return Err(invalid("This site has an agent already. Remove it first."));
        }
        let agent = new_agent(OffsetDateTime::now_utc())?;
        let (folder, id) = (&agent.bundle.folder, agent.bundle.agent_id);
        let place = AgentPlace::beside(address.trim(), folder, id)?;
        let mut settings = settings::write_place(&place);
        settings.insert(settings::MADE.to_owned(), now());

        if let Some(old) = existing {
            self.found().remove(&old.id);
            self.connections.remove_profile(old.id).await?;
        }
        let profile = self
            .connections
            .add_profile(site, AdapterKind::AGENT, settings)
            .await?
            .id;
        // Saved before the files leave this computer.
        let saved = self
            .connections
            .set_credential(profile, CredentialKind::AgentSigningKey, agent.key)
            .await;
        if let Err(error) = saved {
            self.connections.remove_profile(profile).await?;
            return Err(error);
        }
        Ok((profile, agent.bundle))
    }

    async fn revoke(&self, profile: &ConnectionProfile, context: &RunContext) -> Result<bool> {
        let signer = self.signer(profile, profile.credential).await?;
        self.client
            .revoke(&profile.settings, signer.as_ref(), context)
            .await
    }

    /// Answers how, if the folder is gone now.
    async fn delete_files(
        &self,
        profile: &ConnectionProfile,
        place: &AgentPlace,
        context: &RunContext,
    ) -> Option<InstallMethod> {
        let receipt = InstallReceipt {
            agent_id: place.agent(),
            folder: place.folder().to_owned(),
        };
        for kind in WITH_FILES {
            let Ok(Some(other)) = self.profile_of(profile.site_id, &kind) else {
                continue;
            };
            let Ok(session) = self.connections.session(other.id, None).await else {
                continue;
            };
            if let Some(installer) = session.installer()
                && installer.uninstall(&receipt, context).await.is_ok()
            {
                return Some(installer.method());
            }
        }
        None
    }

    /// Opens a connection that can put the agent on its site. If the first one
    /// doesn't work, the other may.
    async fn session_for_files(&self, site: SiteId) -> Result<Arc<Session>> {
        let mut problem = None;
        for kind in WITH_FILES {
            let Some(profile) = self.profile_of(site, &kind)?.filter(|p| p.enabled) else {
                continue;
            };
            match self.connections.session(profile.id, None).await {
                Ok(session) => return Ok(session),
                Err(error) => problem = problem.or(Some(error)),
            }
        }
        Err(problem.unwrap_or_else(|| invalid("This site has no SSH or SFTP connection.")))
    }

    fn profile_of(&self, site: SiteId, kind: &AdapterKind) -> Result<Option<ConnectionProfile>> {
        let profiles = self.connections.site(site)?.profiles;
        Ok(profiles.into_iter().find(|profile| profile.kind == *kind))
    }

    fn agent(&self, id: ProfileId) -> Result<ConnectionProfile> {
        let profile = self.connections.profile(id)?;
        if profile.kind == AdapterKind::AGENT {
            Ok(profile)
        } else {
            Err(invalid("This connection isn't an agent."))
        }
    }

    async fn signer(
        &self,
        profile: &ConnectionProfile,
        credential: Option<CredentialRef>,
    ) -> Result<Box<dyn Signer>> {
        let purpose = Purpose {
            site_id: profile.site_id,
            profile_id: profile.id,
            adapter: AdapterKind::AGENT,
        };
        self.authentication
            .signer(credential.ok_or_else(no_key)?, &purpose)
            .await
    }

    fn lock_of(&self, site: SiteId) -> Arc<RwLock<()>> {
        let mut using = self.using.lock().unwrap_or_else(PoisonError::into_inner);
        using.entry(site).or_default().clone()
    }

    async fn shared(&self, site: SiteId) -> OwnedRwLockReadGuard<()> {
        self.lock_of(site).read_owned().await
    }

    async fn alone(&self, site: SiteId) -> OwnedRwLockWriteGuard<()> {
        self.lock_of(site).write_owned().await
    }

    fn found(&self) -> std::sync::MutexGuard<'_, HashMap<ProfileId, PairedSite>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn context(limit: Duration) -> RunContext {
    RunContext::new(RunId::random(), Instant::now() + limit)
}

fn now() -> String {
    OffsetDateTime::now_utc().unix_timestamp().to_string()
}

fn is_complete(bundle: &AgentBundle, found: &BTreeMap<String, String>) -> bool {
    bundle.files.len() == found.len()
        && bundle
            .files
            .iter()
            .all(|(file, content)| found.get(file) == Some(&crate::signing::hash(content)))
}

fn invalid(message: &str) -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, message)
}

fn no_key() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::CredentialNotFound,
        "The key for this site's agent is missing. Remove the agent and add it again.",
    )
}
