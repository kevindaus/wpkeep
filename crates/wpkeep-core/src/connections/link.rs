//! Keeps one profile connected: connects, retries, and gives up.

use std::{
    hash::{BuildHasher, RandomState},
    pin::pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use time::OffsetDateTime;
use tokio::{
    sync::{Notify, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{Inner, LogKind, OtherSite, identity, secret_copy};
use crate::contracts::{
    Adapter, AdapterSession, CapabilitySet, ConnectionProfile, CredentialKind, DiagnosticKey,
    Effect, ErrorCategory, ErrorCode, InstallationIdentity, KeySetup, ProfileId, ProfileState,
    Result, RunContext, RunId, SecretBytes, UserAction, WpKeepError,
};

const CONNECT_LIMIT: Duration = Duration::from_secs(15);
/// Longer, because it connects twice.
const KEY_SETUP_LIMIT: Duration = Duration::from_secs(40);
/// Longer, because WordPress may have to start several times.
const IDENTIFY_LIMIT: Duration = Duration::from_secs(30);
const RETRY_AFTER: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];
const CHECK_OFFLINE_EVERY: Duration = Duration::from_secs(5 * 60);

/// An open session. It closes when nobody uses it any more, so replacing a
/// session never cuts off a running operation.
pub struct Session {
    inner: Arc<dyn AdapterSession>,
    /// Kept here so that it is forgotten together with the connection, for
    /// example when a credential changes.
    capabilities: Mutex<CapabilitySet>,
}

impl Session {
    fn new(session: Box<dyn AdapterSession>) -> Self {
        Self {
            inner: Arc::from(session),
            capabilities: Mutex::default(),
        }
    }

    /// Runs `work` on what is known about this connection's abilities.
    pub fn with_capabilities<T>(&self, work: impl FnOnce(&mut CapabilitySet) -> T) -> T {
        work(
            &mut self
                .capabilities
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }
}

impl std::ops::Deref for Session {
    type Target = dyn AdapterSession;

    fn deref(&self) -> &Self::Target {
        self.inner.as_ref()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let session = self.inner.clone();
            runtime.spawn(async move { session.close().await });
        }
    }
}

/// The live side of a profile. None of it is stored.
#[derive(Default)]
pub(super) struct Link {
    task: Option<Task>,
    pub session: Option<Arc<Session>>,
    pub checked: Option<Instant>,
    /// Connecting now, or waiting for the next quick retry.
    pub trying: bool,
}

#[derive(Clone)]
pub(super) struct Task {
    cancel: CancellationToken,
    /// Ends the current wait early.
    wake: Arc<Notify>,
    attempts: watch::Receiver<Attempts>,
}

#[derive(Clone, Default)]
struct Attempts {
    count: u32,
    last: Option<Result<()>>,
}

impl Task {
    fn is_running(&self) -> bool {
        // The task owns the sending side.
        self.attempts.has_changed().is_ok()
    }

    /// Waits until more than `seen` attempts have finished.
    pub async fn result_after(mut self, seen: u32) -> Result<()> {
        let _ = self
            .attempts
            .wait_for(|attempts| attempts.count > seen)
            .await;
        // If the task ended meanwhile, its last result is the answer.
        let last = self.attempts.borrow().last.clone();
        last.unwrap_or_else(|| Err(stopped()))
    }
}

impl Link {
    /// Stops connecting and lets go of the session.
    pub fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel.cancel();
        }
        self.session = None;
        self.checked = None;
        self.trying = false;
    }
}

/// What to record after an attempt.
struct Settled {
    state: Option<ProfileState>,
    error: WpKeepError,
    trying: bool,
}

impl Inner {
    /// Connects from the beginning, replacing any earlier attempt. Does
    /// nothing for a profile that is turned off or on a paused site.
    pub(super) fn start(self: &Arc<Self>, profile: ProfileId) -> Option<Task> {
        self.check_usable(profile).ok()?;
        let (results, attempts) = watch::channel(Attempts::default());
        let task = Task {
            cancel: self.shutdown.child_token(),
            wake: Arc::default(),
            attempts,
        };
        self.with_slot(profile, |slot| {
            slot.link.stop();
            slot.link.trying = true;
            slot.link.task = Some(task.clone());
            // Whoever started this has dealt with the old problem. The stored
            // copy keeps it until this attempt has a result.
            if slot.profile.state == ProfileState::ActionNeeded {
                slot.profile.state = ProfileState::Unverified;
                slot.profile.last_error = None;
                slot.problem = None;
            }
        })?;
        self.announce(profile);
        tokio::spawn(self.clone().keep_trying(profile, task.clone(), results));
        Some(task)
    }

    /// Joins the attempt that is running, hurries one that is waiting, or
    /// starts one. Callers at the same time share the result.
    pub(super) async fn next_attempt(self: &Arc<Self>, profile: ProfileId) -> Result<()> {
        let running = self
            .with_slot(profile, |slot| slot.link.task.clone())
            .flatten()
            .filter(Task::is_running);
        if let Some(task) = running {
            let seen = task.attempts.borrow().count;
            task.wake.notify_waiters();
            task.result_after(seen).await
        } else {
            self.start(profile)
                .ok_or_else(stopped)?
                .result_after(0)
                .await
        }
    }

    async fn keep_trying(
        self: Arc<Self>,
        profile: ProfileId,
        task: Task,
        results: watch::Sender<Attempts>,
    ) {
        let mut quick_retries = RETRY_AFTER.into_iter();
        loop {
            self.with_slot(profile, |slot| {
                if !task.cancel.is_cancelled() {
                    slot.link.trying = true;
                }
            });
            self.note(profile, LogKind::Step, "Starting to connect.");
            let result = self.attempt(profile, &task.cancel).await;
            if task.cancel.is_cancelled() {
                return;
            }

            // A site whose database is down often recovers. The login worked,
            // so trying again can't lock the account.
            let retry = result.as_ref().is_err_and(|error| {
                error.code.is_transient() || error.code == ErrorCode::WordpressError
            });
            let quick = if retry { quick_retries.next() } else { None };
            if let Err(error) = &result {
                tracing::info!(%profile, code = ?error.code, "could not connect");
                self.note(profile, LogKind::Failed, &explain(error));
                if retry {
                    self.note(
                        profile,
                        LogKind::Step,
                        if quick.is_some() {
                            "WPKeep tries again by itself in a moment."
                        } else {
                            "WPKeep tries again by itself every five minutes."
                        },
                    );
                }
                if !retry && !is_before_login(error) {
                    // It may be wrong, and must not be sent again.
                    self.with_slot(profile, |slot| slot.password = None);
                }
                let state = match (retry, quick) {
                    (true, Some(_)) => None,
                    (true, None) => Some(ProfileState::Offline),
                    (false, _) => Some(ProfileState::ActionNeeded),
                };
                self.settle(
                    profile,
                    &task.cancel,
                    Settled {
                        state,
                        error: error.clone(),
                        trying: quick.is_some(),
                    },
                )
                .await;
            }

            // Listen before publishing, so that a caller who reads the result
            // and asks for another attempt is always heard.
            let mut woken = pin!(task.wake.notified());
            woken.as_mut().enable();
            results.send_modify(|attempts| {
                attempts.count += 1;
                attempts.last = Some(result);
            });
            if !retry {
                return;
            }
            tokio::select! {
                () = task.cancel.cancelled() => return,
                () = woken => {}
                () = tokio::time::sleep(quick.map_or(CHECK_OFFLINE_EVERY, with_jitter)) => {}
            }
        }
    }

    async fn attempt(
        self: &Arc<Self>,
        profile: ProfileId,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let (_, record) = self.profile(profile)?;
        let password = self
            .with_slot(profile, |slot| slot.password.clone())
            .flatten();
        let opened = if let Some(password) = password {
            self.open_with_new_key(&record, &password, cancel).await?
        } else {
            let context = self.logged(profile, limited(CONNECT_LIMIT, cancel));
            self.adapter(&record.kind)?
                .open(&record, self.authentication.clone(), &context)
                .await
                .map_err(as_connect_error)?
        };
        let session = Session::new(opened);
        let context = self.logged(profile, limited(IDENTIFY_LIMIT, cancel));
        let found = identify(&session, &context).await?;

        let _writing = self.writing.lock().await;
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        self.accept(profile, found, Some(session)).await
    }

    /// Replaces the password with WPKeep's own key, on the server and here.
    async fn open_with_new_key(
        self: &Arc<Self>,
        record: &ConnectionProfile,
        password: &SecretBytes,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn AdapterSession>> {
        let adapter = self.adapter(&record.kind)?;
        // Saved before any server gets it, so that it can't be lost.
        let key = self.own_key(adapter.as_ref()).await?;
        let context = self.logged(record.id, limited(KEY_SETUP_LIMIT, cancel));
        let setup = KeySetup {
            password: secret_copy(password),
            key: secret_copy(&key),
        };
        let session = context
            .limit(
                Effect::Unknown,
                adapter.open_with_new_key(record, setup, &context),
            )
            .await
            .map_err(as_connect_error)?;

        let _writing = self.writing.lock().await;
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        let (_, mut now) = self.profile(record.id)?;
        let before = now.clone();
        let credential = self
            .store_secret(
                now.site_id,
                now.credential,
                CredentialKind::SshPrivateKey,
                key,
            )
            .await?;
        now.credential = Some(credential);
        let saved = self.store.save_profile(&now).await;
        self.undo_unless_saved(&saved, &before, credential).await;
        saved?;
        self.with_slot(record.id, |slot| {
            slot.profile.credential = Some(credential);
            slot.password = None;
        });
        self.note(
            record.id,
            LogKind::Step,
            "WPKeep logs in with its key from now on. The password isn't saved.",
        );
        Ok(session)
    }

    async fn own_key(&self, adapter: &dyn Adapter) -> Result<SecretBytes> {
        let _making = self.making_key.lock().await;
        match self.credentials.own_key().await {
            Ok(Some(key)) => return Ok(key),
            Ok(None) => {}
            // Lost for good. Sites that use it have their own copies.
            Err(error) if error.code == ErrorCode::CredentialUnreadable => {}
            Err(error) => return Err(error),
        }
        let key = adapter.new_key()?;
        self.credentials.save_own_key(secret_copy(&key)).await?;
        Ok(key)
    }

    /// Lets an adapter write its steps into the connection's log.
    fn logged(self: &Arc<Self>, profile: ProfileId, mut context: RunContext) -> RunContext {
        let manager = Arc::downgrade(self);
        let cancel = context.cancel.clone();
        context.on_progress = Some(Arc::new(move |progress| {
            // A replaced attempt must not mix its steps with the new one's.
            if let Some(manager) = manager.upgrade()
                && !cancel.is_cancelled()
            {
                manager.note(profile, LogKind::Step, &progress.phase);
            }
        }));
        context
    }

    /// Checks again that an open session still works and still reaches the
    /// same installation.
    pub(super) async fn recheck(
        self: &Arc<Self>,
        profile: ProfileId,
        session: &Arc<Session>,
    ) -> Result<()> {
        let result = async {
            let context = limited(IDENTIFY_LIMIT, &self.shutdown);
            let found = identify(session, &context).await?;
            let _writing = self.writing.lock().await;
            self.accept(profile, found, None).await
        }
        .await;
        if let Err(error) = &result {
            self.connection_failed(profile, session, error).await;
        }
        result
    }

    /// Records a working connection. The caller must hold `writing`.
    async fn accept(
        &self,
        profile: ProfileId,
        found: InstallationIdentity,
        session: Option<Session>,
    ) -> Result<()> {
        let (mut site, mut record) = self.profile(profile)?;
        let Some(identity) = identity::reconcile(site.identity.as_ref(), found.clone()) else {
            tracing::warn!(site = %site.id, %profile, "reached a different installation");
            self.with_slot(profile, |slot| {
                slot.other = site.identity.map(|known| OtherSite {
                    finding: Uuid::new_v4(),
                    known,
                    found,
                });
            });
            return Err(WpKeepError::harmless(
                ErrorCode::IdentityMismatch,
                "This connection leads to a different WordPress site than before.",
            )
            .with_action(UserAction::ConfirmIdentity));
        };
        if site.identity.as_ref() != Some(&identity) {
            site.identity = Some(identity);
            self.store.save_site(&site).await?;
        }
        let connected = session
            .is_some()
            .then_some(site.identity.as_ref())
            .flatten()
            .map(|identity| match identity.home_url.as_str() {
                "" => "Connected.".to_owned(),
                address => format!("Connected to {address}."),
            });
        if let Some(session) = &session {
            record.settings.extend(session.found_settings());
        }
        record.state = ProfileState::Ok;
        record.last_error = None;
        record.last_checked_at = Some(OffsetDateTime::now_utc());
        self.store.save_profile(&record).await?;

        self.with_entry(site.id, |entry| entry.site = site.clone());
        self.with_slot(profile, |slot| {
            slot.profile = record;
            slot.problem = None;
            slot.other = None;
            slot.link.trying = false;
            slot.link.checked = Some(Instant::now());
            if let Some(session) = session {
                slot.link.session = Some(Arc::new(session));
            }
            if let Some(connected) = connected {
                slot.log.add(LogKind::Connected, &connected);
            }
        });
        self.announce(profile);
        Ok(())
    }

    async fn settle(&self, profile: ProfileId, cancel: &CancellationToken, settled: Settled) {
        let _writing = self.writing.lock().await;
        if cancel.is_cancelled() {
            return;
        }
        let record = self.with_slot(profile, |slot| {
            if let Some(state) = settled.state {
                slot.profile.state = state;
            }
            slot.profile.last_error = Some(settled.error.code);
            slot.problem = Some(settled.error.message);
            slot.profile.last_checked_at = Some(OffsetDateTime::now_utc());
            slot.link.trying = settled.trying;
            slot.profile.clone()
        });
        if let Some(record) = record {
            // The store logs its own failures, and the state in memory is
            // still right.
            let _ = self.store.save_profile(&record).await;
            self.announce(profile);
        }
    }

    /// Reacts to an error from a session that was working until now.
    pub(super) async fn connection_failed(
        self: &Arc<Self>,
        profile: ProfileId,
        session: &Arc<Session>,
        error: &WpKeepError,
    ) {
        use ErrorCategory::{Authentication, Credential, Trust};

        let lost = matches!(
            error.code,
            ErrorCode::ConnectionLost | ErrorCode::ConnectTimeout | ErrorCode::DnsFailed
        );
        let refused = matches!(error.code.category(), Authentication | Credential | Trust);
        if !lost && !refused {
            return;
        }
        // An old session says nothing about the one that replaced it.
        let current = self.with_slot(profile, |slot| {
            let current = slot
                .link
                .session
                .as_ref()
                .is_some_and(|open| Arc::ptr_eq(open, session));
            if current {
                slot.link.stop();
            }
            current
        });
        if current != Some(true) {
            return;
        }
        self.note(
            profile,
            LogKind::Failed,
            &format!("The connection stopped working. {}", explain(error)),
        );
        let state = if lost {
            ProfileState::Unverified
        } else {
            ProfileState::ActionNeeded
        };
        self.settle(
            profile,
            &self.shutdown,
            Settled {
                state: Some(state),
                error: error.clone(),
                trying: false,
            },
        )
        .await;
        if lost {
            self.start(profile);
        }
    }
}

/// The user can solve these while WPKeep still waits to log in.
fn is_before_login(error: &WpKeepError) -> bool {
    matches!(
        error.code,
        ErrorCode::HostKeyUnknown
            | ErrorCode::HostKeyChanged
            | ErrorCode::VaultLocked
            | ErrorCode::VaultUnavailable
    )
}

fn limited(limit: Duration, cancel: &CancellationToken) -> RunContext {
    let mut context = RunContext::new(RunId::random(), Instant::now() + limit);
    context.cancel = cancel.clone();
    context
}

async fn identify(session: &Session, context: &RunContext) -> Result<InstallationIdentity> {
    context
        .limit(Effect::None, session.identify(context))
        .await
        .map_err(as_connect_error)
}

/// The message, and the exit code for people who look into it further.
fn explain(error: &WpKeepError) -> String {
    match error.diagnostics.get(&DiagnosticKey::ExitCode) {
        Some(code) => format!("{} (Exit code {code}.)", error.message),
        None => error.message.clone(),
    }
}

fn as_connect_error(mut error: WpKeepError) -> WpKeepError {
    if error.code == ErrorCode::OperationTimedOut {
        error.code = ErrorCode::ConnectTimeout;
    }
    error
}

pub(super) fn stopped() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::Cancelled, "The connection was stopped.")
}

/// Adds up to a fifth, so that many sites on one host do not retry together.
fn with_jitter(delay: Duration) -> Duration {
    let random = RandomState::new().hash_one(0) % 1000;
    delay + delay * u32::try_from(random).unwrap_or(0) / 5000
}
