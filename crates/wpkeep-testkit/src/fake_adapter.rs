use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use wpkeep_core::{
    contracts::{
        Adapter, AdapterKind, AdapterSession, Authentication, BackupPart, BackupSink, BackupSource,
        CapabilityId, CapabilityReport, CapabilityState, ConnectionProfile, Effect, ErrorCode,
        IdentityStrength, InstallationIdentity, KeySetup, Operation, OperationId, Purpose, Result,
        RunContext, RunId, SecretBytes, UserAction, WpKeepError,
    },
    operations::{RESTORE_BEGINS, SiteRestore},
};

use crate::SECRET_MARKER;

/// A way for the fake to break the adapter contract on purpose. The adapter
/// suite must catch each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Defect {
    LeaksSecretInError,
    IgnoresCancellation,
    IgnoresDeadline,
    AcceptsAnyCredential,
    ClaimsUnknownOperation,
    SkipsProbedOperation,
    WorksAfterClose,
    BlamesNetworkForBadPassword,
    IdentityChangesEachTime,
}

struct State {
    password: String,
    keys_made: u32,
    installed_keys: Vec<Vec<u8>>,
    identity: InstallationIdentity,
    found_settings: BTreeMap<String, String>,
    answers: BTreeMap<OperationId, Value>,
    /// Answers that change once another operation has run.
    later: BTreeMap<OperationId, (OperationId, Value)>,
    backup: Vec<(BackupPart, Vec<u8>)>,
    capabilities: HashMap<OperationId, CapabilityState>,
    open_failures: VecDeque<WpKeepError>,
    run_failures: VecDeque<WpKeepError>,
    delay: Duration,
    open_delay: Duration,
    opens: u32,
    identifies: u32,
    begun: Vec<OperationId>,
    runs: Vec<(OperationId, RunId)>,
    defect: Option<Defect>,
}

/// An adapter that contacts nothing. Tests decide what it answers and how it
/// fails. Clones share the same state, so a test can keep one and watch.
#[derive(Clone)]
pub struct FakeAdapter {
    kind: AdapterKind,
    handles: BTreeSet<OperationId>,
    state: Arc<Mutex<State>>,
}

impl FakeAdapter {
    #[must_use]
    pub fn new(kind: AdapterKind, answers: impl IntoIterator<Item = (OperationId, Value)>) -> Self {
        let answers: BTreeMap<_, _> = answers.into_iter().collect();
        Self {
            kind,
            handles: answers.keys().cloned().collect(),
            state: Arc::new(Mutex::new(State {
                password: format!("{SECRET_MARKER}-correct"),
                keys_made: 0,
                installed_keys: Vec::new(),
                identity: InstallationIdentity {
                    home_url: "https://example.com".to_owned(),
                    database_hash: Some("fake-database".to_owned()),
                    agent_id: None,
                    strength: IdentityStrength::Verified,
                },
                found_settings: BTreeMap::new(),
                answers,
                later: BTreeMap::new(),
                backup: Vec::new(),
                capabilities: HashMap::new(),
                open_failures: VecDeque::new(),
                run_failures: VecDeque::new(),
                delay: Duration::ZERO,
                open_delay: Duration::ZERO,
                opens: 0,
                identifies: 0,
                begun: Vec::new(),
                runs: Vec::new(),
                defect: None,
            })),
        }
    }

    #[must_use]
    pub fn with_password(self, password: &str) -> Self {
        password.clone_into(&mut self.state().password);
        self
    }

    /// What a backup of the site consists of. A restore replaces it.
    #[must_use]
    pub fn with_backup(self, parts: impl IntoIterator<Item = (BackupPart, Vec<u8>)>) -> Self {
        self.state().backup = parts.into_iter().collect();
        self
    }

    #[must_use]
    pub fn backup(&self) -> Vec<(BackupPart, Vec<u8>)> {
        self.state().backup.clone()
    }

    #[must_use]
    pub fn password(&self) -> String {
        self.state().password.clone()
    }

    pub fn set_identity(&self, identity: InstallationIdentity) {
        self.state().identity = identity;
    }

    /// What its sessions find out by themselves.
    pub fn set_found_settings(&self, settings: BTreeMap<String, String>) {
        self.state().found_settings = settings;
    }

    pub fn set_answer(&self, operation: OperationId, answer: Value) {
        self.state().answers.insert(operation, answer);
    }

    /// From the next run of `after` on, `operation` is answered like this.
    pub fn set_answer_after(&self, after: OperationId, operation: OperationId, answer: Value) {
        self.state().later.insert(after, (operation, answer));
    }

    pub fn set_capability(&self, operation: OperationId, state: CapabilityState) {
        self.state().capabilities.insert(operation, state);
    }

    /// Makes every operation take this long.
    pub fn set_delay(&self, delay: Duration) {
        self.state().delay = delay;
    }

    /// Makes every attempt to connect take this long.
    pub fn set_open_delay(&self, delay: Duration) {
        self.state().open_delay = delay;
    }

    /// Queues a failure for the next attempt to connect.
    pub fn fail_next_open(&self, error: WpKeepError) {
        self.state().open_failures.push_back(error);
    }

    /// Queues a failure for the next operation.
    pub fn fail_next_run(&self, error: WpKeepError) {
        self.state().run_failures.push_back(error);
    }

    pub fn set_defect(&self, defect: Defect) {
        self.state().defect = Some(defect);
    }

    /// How often something tried to connect.
    #[must_use]
    pub fn opens(&self) -> u32 {
        self.state().opens
    }

    /// The keys that the account accepts, in the order they were set up.
    #[must_use]
    pub fn installed_keys(&self) -> Vec<Vec<u8>> {
        self.state().installed_keys.clone()
    }

    /// Every operation that reached the site, in order.
    #[must_use]
    pub fn runs(&self) -> Vec<(OperationId, RunId)> {
        self.state().runs.clone()
    }

    /// Every operation that the site was asked for, also while it's still
    /// waiting to be answered.
    #[must_use]
    pub fn begun(&self) -> Vec<OperationId> {
        self.state().begun.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn has(&self, defect: Defect) -> bool {
        self.state().defect == Some(defect)
    }

    async fn check_password(
        &self,
        profile: &ConnectionProfile,
        authentication: &dyn Authentication,
    ) -> Result<()> {
        let Some(credential) = profile.credential else {
            return Err(WpKeepError::harmless(
                ErrorCode::CredentialNotFound,
                "Add a password for this connection.",
            )
            .with_action(UserAction::UpdateCredentials));
        };
        let purpose = Purpose {
            site_id: profile.site_id,
            profile_id: profile.id,
            adapter: self.kind.clone(),
        };
        let secret = authentication.lease(credential, &purpose).await?;
        let is_installed = |key: &Vec<u8>| key == secret.expose();
        if self.state().installed_keys.iter().any(is_installed) {
            return Ok(());
        }
        self.compare(secret.expose())
    }

    fn compare(&self, password: &[u8]) -> Result<()> {
        if password == self.password().as_bytes() || self.has(Defect::AcceptsAnyCredential) {
            return Ok(());
        }
        let code = if self.has(Defect::BlamesNetworkForBadPassword) {
            ErrorCode::ConnectionLost
        } else {
            ErrorCode::AuthRejected
        };
        let mut message = "The server rejected the password.".to_owned();
        if self.has(Defect::LeaksSecretInError) {
            message.push_str(&String::from_utf8_lossy(password));
        }
        Err(WpKeepError::harmless(code, message).with_action(UserAction::UpdateCredentials))
    }
}

#[async_trait]
impl Adapter for FakeAdapter {
    fn kind(&self) -> AdapterKind {
        self.kind.clone()
    }

    fn handles(&self) -> &BTreeSet<OperationId> {
        &self.handles
    }

    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        self.connect(context).await?;
        context
            .limit(
                Effect::None,
                self.check_password(profile, authentication.as_ref()),
            )
            .await?;
        Ok(self.session())
    }

    fn new_key(&self) -> Result<SecretBytes> {
        let mut state = self.state();
        state.keys_made += 1;
        let key = format!("{SECRET_MARKER}-key-{}", state.keys_made);
        Ok(SecretBytes::new(key.into_bytes()))
    }

    async fn open_with_new_key(
        &self,
        _: &ConnectionProfile,
        setup: KeySetup,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        self.connect(context).await?;
        self.compare(setup.password.expose())?;
        self.state()
            .installed_keys
            .push(setup.key.expose().to_vec());
        Ok(self.session())
    }
}

impl FakeAdapter {
    fn session(&self) -> Box<dyn AdapterSession> {
        Box::new(FakeSession {
            adapter: self.clone(),
            closed: Mutex::new(false),
        })
    }

    async fn connect(&self, context: &RunContext) -> Result<()> {
        let (failure, delay) = {
            let mut state = self.state();
            state.opens += 1;
            (state.open_failures.pop_front(), state.open_delay)
        };
        context
            .limit(Effect::None, async {
                tokio::time::sleep(delay).await;
                Ok(())
            })
            .await?;
        failure.map_or(Ok(()), Err)
    }
}

struct FakeSession {
    adapter: FakeAdapter,
    closed: Mutex<bool>,
}

impl FakeSession {
    fn check_open(&self) -> Result<()> {
        let closed = *self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if closed && !self.adapter.has(Defect::WorksAfterClose) {
            return Err(WpKeepError::harmless(
                ErrorCode::ConnectionLost,
                "The connection is closed.",
            ));
        }
        Ok(())
    }

    async fn copy_to(&self, sink: &dyn BackupSink) -> Result<()> {
        let parts = self.adapter.state().backup.clone();
        let size = parts.iter().map(|(_, data)| data.len() as u64).sum();
        sink.expect(Some(size)).await?;
        for (part, data) in parts {
            sink.begin(part).await?;
            sink.write(data).await?;
            sink.end().await?;
        }
        Ok(())
    }

    async fn put_back(
        &self,
        source: &dyn BackupSource,
        is_whole: bool,
        context: &RunContext,
    ) -> Result<()> {
        let parts = context.limit(Effect::None, async {
            let mut parts = Vec::new();
            while let Some(part) = source.next().await? {
                let mut data = Vec::new();
                while let Some(piece) = source.read().await? {
                    data.extend(piece);
                }
                parts.push((part, data));
            }
            Ok(parts)
        });
        let parts = parts.await?;
        if !is_whole {
            return Ok(());
        }
        context.step(RESTORE_BEGINS);
        context.limit(Effect::None, async { Ok(()) }).await?;
        self.adapter.state().backup = parts;
        Ok(())
    }

    async fn answer(&self, operation: &OperationId, context: &RunContext) -> Result<Value> {
        let delay = {
            let mut state = self.adapter.state();
            state.begun.push(operation.clone());
            state.delay
        };
        tokio::time::sleep(delay).await;

        let mut state = self.adapter.state();
        state.runs.push((operation.clone(), context.run_id));
        if let Some(error) = state.run_failures.pop_front() {
            return Err(error);
        }
        if let Some((other, answer)) = state.later.remove(operation) {
            state.answers.insert(other, answer);
        }
        Ok(state.answers.get(operation).cloned().unwrap_or(Value::Null))
    }
}

#[async_trait]
impl AdapterSession for FakeSession {
    fn found_settings(&self) -> BTreeMap<String, String> {
        self.adapter.state().found_settings.clone()
    }

    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity> {
        self.check_open()?;
        context
            .limit(Effect::None, async {
                let mut state = self.adapter.state();
                state.identifies += 1;
                let mut identity = state.identity.clone();
                if state.defect == Some(Defect::IdentityChangesEachTime) {
                    identity.home_url = format!("https://{}.example.com", state.identifies);
                }
                Ok(identity)
            })
            .await
    }

    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>> {
        self.check_open()?;
        context
            .limit(Effect::None, async {
                let skip = usize::from(self.adapter.has(Defect::SkipsProbedOperation));
                let state = self.adapter.state();
                operations
                    .iter()
                    .skip(skip)
                    .map(|operation| {
                        let known = self.adapter.handles.contains(operation)
                            || state.defect == Some(Defect::ClaimsUnknownOperation);
                        let found = if known {
                            state
                                .capabilities
                                .get(operation)
                                .copied()
                                .unwrap_or(CapabilityState::Supported)
                        } else {
                            CapabilityState::Unsupported
                        };
                        Ok(CapabilityReport {
                            capability: CapabilityId::try_from(operation.as_str().to_owned())
                                .map_err(|_| {
                                    WpKeepError::harmless(
                                        ErrorCode::InvalidInput,
                                        "This name can't be a capability.",
                                    )
                                })?,
                            adapter: self.adapter.kind.clone(),
                            state: found,
                            reason: (found != CapabilityState::Supported)
                                .then(|| "The fake was told to say so.".to_owned()),
                            checked_at: OffsetDateTime::now_utc(),
                        })
                    })
                    .collect()
            })
            .await
    }

    async fn run(
        &self,
        operation: &OperationId,
        _input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        self.check_open()?;
        if !self.adapter.handles.contains(operation)
            && !self.adapter.has(Defect::ClaimsUnknownOperation)
        {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This connection can't do that.",
            ));
        }

        let mut context = context.clone();
        if self.adapter.has(Defect::IgnoresCancellation) {
            context.cancel = tokio_util::sync::CancellationToken::new();
        }
        if self.adapter.has(Defect::IgnoresDeadline) {
            context.deadline += Duration::from_secs(3600);
        }
        if let Some(source) = &context.restore {
            self.put_back(source.as_ref(), *operation == SiteRestore::ID, &context)
                .await?;
        }
        context
            .limit(Effect::Unknown, async {
                if let Some(sink) = &context.backup {
                    self.copy_to(sink.as_ref()).await?;
                }
                self.answer(operation, &context).await
            })
            .await
    }

    async fn close(&self) {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = true;
    }
}
