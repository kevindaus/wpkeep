use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use tokio::{
    sync::{OwnedRwLockReadGuard, RwLock},
    time::Instant,
};

use super::{
    backup::SiteBackup,
    capabilities::{probe, readiness},
    confirmations::Confirmations,
    registry::Registry,
};
use crate::{
    connections::{ConnectionManager, Session, SiteSnapshot},
    contracts::{
        AdapterKind, CapabilityId, CapabilityReport, CapabilityService, CapabilitySet,
        CapabilityState, ConfirmationToken, Connection, ConnectionProfile, ConnectionStatus,
        Effect, ErrorCategory, ErrorCode, ExecuteOptions, HoldId, Operation, OperationDefinition,
        OperationId, OperationRun, Outcome, Result, Risk, RunContext, RunId, RunMeta, RunState,
        RunStore, Site, SiteId, UserAction, WpKeepError, interrupted_effect,
    },
};

/// Before a change, a connection must have been checked this recently.
const FRESH_FOR_CHANGES: Duration = Duration::from_secs(60);
const PAUSE_BEFORE_RETRY: Duration = Duration::from_secs(1);

/// Runs every operation. Nothing else in WPKeep calls an adapter's handler.
pub struct Dispatcher {
    pub(super) connections: Arc<ConnectionManager>,
    pub(super) registry: Registry,
    runs: Arc<dyn RunStore>,
    confirmations: Confirmations,
    /// Reads on a site run together. A change runs alone.
    turns: Mutex<HashMap<SiteId, Arc<RwLock<()>>>>,
    /// Sites with a backup that waits or runs. It can take hours, so a change
    /// is refused instead of waiting for its turn.
    backing_up: Mutex<HashSet<SiteId>>,
    /// Sites that a longer piece of work has to itself.
    held: Mutex<HashMap<SiteId, HoldId>>,
    next_hold: AtomicU64,
}

/// Keeps a site for one piece of work with several changes, until it is
/// dropped.
pub struct Hold {
    dispatcher: Arc<Dispatcher>,
    site: SiteId,
    id: HoldId,
}

impl Hold {
    /// For [`ExecuteOptions::hold`].
    #[must_use]
    pub fn id(&self) -> HoldId {
        self.id
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.dispatcher.held().remove(&self.site);
    }
}

fn is_held() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PolicyBlocked,
        "WPKeep is updating this site. Try again when that is done.",
    )
}

/// Marks a site for as long as its backup takes.
struct BackingUp<'a> {
    sites: &'a Mutex<HashSet<SiteId>>,
    site: SiteId,
}

impl<'a> BackingUp<'a> {
    fn begin(sites: &'a Mutex<HashSet<SiteId>>, site: SiteId) -> Result<Self> {
        let mut busy = sites.lock().unwrap_or_else(PoisonError::into_inner);
        if busy.insert(site) {
            Ok(Self { sites, site })
        } else {
            Err(is_backing_up())
        }
    }
}

impl Drop for BackingUp<'_> {
    fn drop(&mut self) {
        let mut busy = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
        busy.remove(&self.site);
    }
}

fn is_backing_up() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PolicyBlocked,
        "WPKeep is backing up this site. Try again when the backup is done, or cancel it.",
    )
}

/// How the user agreed to a change.
#[derive(Clone, Copy)]
pub enum Agreement<'a> {
    /// To this one, if the site needs that.
    Now(Option<&'a ConfirmationToken>),
    /// Once for all times, by a setting.
    Standing,
}

/// What became of work that needs none of the site's connections.
pub enum Beside<T> {
    Done(T),
    /// Nothing happened, for this reason. A connection may be able to do it.
    NoWayIn(WpKeepError),
}

/// How far a run got.
#[derive(Default)]
struct Trail {
    adapter: Option<AdapterKind>,
    attempts: u32,
}

/// What to do after an attempt failed.
enum Next {
    SameAdapter,
    OtherAdapter,
    GiveUp,
}

impl Dispatcher {
    #[must_use]
    pub fn new(
        connections: Arc<ConnectionManager>,
        registry: Registry,
        runs: Arc<dyn RunStore>,
    ) -> Self {
        Self {
            connections,
            registry,
            runs,
            confirmations: Confirmations::default(),
            turns: Mutex::default(),
            backing_up: Mutex::default(),
            held: Mutex::default(),
            next_hold: AtomicU64::default(),
        }
    }

    /// Refuses all changes of the site that don't name this hold. Reading goes
    /// on. Fails if something else has the site.
    pub fn hold(self: &Arc<Self>, site: SiteId) -> Result<Hold> {
        self.connections.site(site)?;
        let id = HoldId(self.next_hold.fetch_add(1, Ordering::Relaxed));
        let mut held = self.held();
        if held.contains_key(&site) {
            return Err(is_held());
        }
        held.insert(site, id);
        drop(held);
        Ok(Hold {
            dispatcher: self.clone(),
            site,
            id,
        })
    }

    #[must_use]
    pub fn is_held(&self, site: SiteId) -> bool {
        self.held().contains_key(&site)
    }

    fn held(&self) -> MutexGuard<'_, HashMap<SiteId, HoldId>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The only thing a feature needs in order to work with a site.
    pub fn connection(self: &Arc<Self>, site: SiteId) -> Result<SiteConnection> {
        self.connections.site(site)?;
        Ok(SiteConnection {
            dispatcher: self.clone(),
            site,
        })
    }

    /// Records that the user agreed to exactly this. The token works once,
    /// within five minutes.
    pub fn confirm(
        &self,
        site: SiteId,
        operation: &OperationId,
        input: Value,
    ) -> Result<ConfirmationToken> {
        self.definition(operation, &input)?;
        self.connections.site(site)?;
        Ok(self.confirmations.issue(site, operation.clone(), input))
    }

    pub async fn execute(
        &self,
        site: SiteId,
        operation: &OperationId,
        input: Value,
        options: ExecuteOptions,
    ) -> Outcome<Value> {
        let started = Instant::now();
        let run_id = RunId::random();
        let mut trail = Trail::default();
        let result = self
            .run(site, operation, input, options, run_id, &mut trail)
            .await;
        Outcome {
            meta: RunMeta {
                run_id,
                adapter: trail.adapter,
                attempts: trail.attempts,
                duration: started.elapsed(),
            },
            result,
        }
    }

    async fn run(
        &self,
        site: SiteId,
        operation: &OperationId,
        input: Value,
        options: ExecuteOptions,
        run_id: RunId,
        trail: &mut Trail,
    ) -> Result<Value> {
        let definition = self.definition(operation, &input)?;
        let snapshot = self.connections.site(site)?;
        allow(&snapshot.site, definition.risk)?;
        self.check_agreed(
            &snapshot.site,
            definition,
            &input,
            options.confirmation.as_ref(),
        )?;

        let limit = options
            .timeout
            .map_or(definition.timeout, |wanted| wanted.min(definition.timeout));
        let context = RunContext {
            run_id,
            deadline: Instant::now() + limit,
            cancel: options.cancel,
            on_progress: options.on_progress,
            backup: options.backup,
            restore: options.restore,
            download: options.download,
            upload: options.upload,
            history: options.history,
        };

        let _backup = if definition.id == SiteBackup::ID {
            Some(BackingUp::begin(&self.backing_up, site)?)
        } else {
            None
        };
        if definition.risk.changes_site() {
            if let Some(id) = self.held().get(&site)
                && options.hold != Some(*id)
            {
                return Err(is_held());
            }
            let busy = self
                .backing_up
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if busy.contains(&site) {
                return Err(is_backing_up());
            }
        }

        let turn = self.turn(site);
        let (_reading, _changing);
        if definition.lets_others_pass {
            context
                .limit(Effect::None, async {
                    drop(turn.read().await);
                    Ok(())
                })
                .await?;
        } else if definition.risk.changes_site() {
            _changing = context
                .limit(Effect::None, async { Ok(turn.write().await) })
                .await?;
        } else {
            _reading = context
                .limit(Effect::None, async { Ok(turn.read().await) })
                .await?;
        }
        // The user may have paused the site or changed its rules meanwhile.
        let snapshot = self.connections.site(site)?;
        allow(&snapshot.site, definition.risk)?;

        let mut run = new_record(run_id, &snapshot.site, operation);
        // Without a record, nothing runs.
        self.runs.save_run(&run).await?;
        let result = self
            .try_adapters(&snapshot, definition, &input, &context, trail)
            .await;

        run.adapter = trail.adapter.clone();
        close_record(&mut run, &result);
        tracing::info!(
            run = %run_id, %site, %operation, adapter = ?run.adapter, code = ?run.error,
            attempts = trail.attempts, "operation finished"
        );
        // The work is done either way. A record that stays "running" is shown
        // as unknown at the next start, which is safe.
        let _ = self.runs.save_run(&run).await;
        result
    }

    /// Runs `work`, a change that needs none of the site's connections, by the
    /// same rules as [`Self::execute`]. Reads and backups can go on meanwhile,
    /// as they do when a visitor makes WordPress do the same. If WPKeep is
    /// changing the site, it is refused and doesn't wait.
    ///
    /// If `work` finds no way in, the site's connections do it instead.
    pub async fn run_beside<O: Operation>(
        &self,
        site: SiteId,
        agreement: Agreement<'_>,
        work: impl Future<Output = Result<Beside<O::Output>>>,
    ) -> Result<O::Output> {
        let input = Value::Object(serde_json::Map::new());
        let definition = self.definition(&O::ID, &input)?;
        let snapshot = self.connections.site(site)?;
        allow(&snapshot.site, definition.risk)?;
        let _turn = self.turn_beside(site)?;
        let Agreement::Now(token) = agreement else {
            // It happens too often to record each run.
            let mut trail = Trail::default();
            return self
                .beside::<O>(
                    &snapshot,
                    definition,
                    &input,
                    work,
                    RunId::random(),
                    &mut trail,
                )
                .await;
        };
        self.check_agreed(&snapshot.site, definition, &input, token)?;

        let mut run = new_record(RunId::random(), &snapshot.site, &O::ID);
        // Without a record, nothing runs.
        self.runs.save_run(&run).await?;
        let mut trail = Trail::default();
        let result = self
            .beside::<O>(&snapshot, definition, &input, work, run.id, &mut trail)
            .await;
        run.adapter = trail.adapter;
        close_record(&mut run, &result);
        tracing::info!(
            run = %run.id, %site, operation = %O::ID, adapter = ?run.adapter, code = ?run.error,
            "operation finished"
        );
        let _ = self.runs.save_run(&run).await;
        result
    }

    async fn beside<O: Operation>(
        &self,
        snapshot: &SiteSnapshot,
        definition: &OperationDefinition,
        input: &Value,
        work: impl Future<Output = Result<Beside<O::Output>>>,
        run: RunId,
        trail: &mut Trail,
    ) -> Result<O::Output> {
        let refused = match work.await? {
            Beside::Done(output) => return Ok(output),
            Beside::NoWayIn(refused) => refused,
        };
        let context = RunContext::new(run, Instant::now() + definition.timeout);
        let result = self
            .try_adapters(snapshot, definition, input, &context, trail)
            .await;
        match result {
            Ok(value) => serde_json::from_value(value).map_err(|_| {
                WpKeepError::new(
                    ErrorCode::InvalidResponse,
                    interrupted_effect(definition.risk),
                    "The site sent an answer WPKeep doesn't understand.",
                )
            }),
            Err(error) if error.code == ErrorCode::NoAdapter => Err(refused),
            // Nothing happened, so both reasons matter.
            Err(mut error) if error.effect == Effect::None => {
                error.message = format!("{} {}", refused.message, error.message);
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    /// Keeps changes away from the site until the answer is dropped.
    fn turn_beside(&self, site: SiteId) -> Result<OwnedRwLockReadGuard<()>> {
        if self.is_held(site) {
            return Err(is_held());
        }
        let is_backing_up_now = self
            .backing_up
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&site);
        if is_backing_up_now {
            return Err(is_backing_up());
        }
        self.turn(site).try_read_owned().map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::PolicyBlocked,
                "WPKeep is changing this site. Try again when that is done.",
            )
        })
    }

    fn check_agreed(
        &self,
        site: &Site,
        definition: &OperationDefinition,
        input: &Value,
        token: Option<&ConfirmationToken>,
    ) -> Result<()> {
        let agreed = !site.policy.needs_confirmation(definition.risk)
            || token.is_some_and(|token| {
                self.confirmations
                    .redeem(token, site.id, &definition.id, input)
            });
        if agreed {
            Ok(())
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::ConfirmationRequired,
                "Confirm this action first.",
            ))
        }
    }

    /// Uses the site's connections in the preferred order.
    async fn try_adapters(
        &self,
        snapshot: &SiteSnapshot,
        definition: &OperationDefinition,
        input: &Value,
        context: &RunContext,
        trail: &mut Trail,
    ) -> Result<Value> {
        // The preferred connection's problem explains a failure best.
        let mut first_error = None;
        for profile in self.candidates(snapshot, &definition.id) {
            match self
                .try_adapter(profile, definition, input, context, trail)
                .await
            {
                Ok(value) => return Ok(value),
                Err((error, Next::OtherAdapter)) => {
                    first_error.get_or_insert(error);
                }
                Err((error, _)) => return Err(error),
            }
        }
        Err(first_error.unwrap_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::NoAdapter,
                "None of this site's connections can do this.",
            )
        }))
    }

    async fn try_adapter(
        &self,
        profile: &ConnectionProfile,
        definition: &OperationDefinition,
        input: &Value,
        context: &RunContext,
        trail: &mut Trail,
    ) -> Result<Value, (WpKeepError, Next)> {
        let already = trail.attempts;
        loop {
            let before = trail.attempts;
            let error = match self
                .attempt(profile, definition, input, context, trail)
                .await
            {
                Ok(value) => return Ok(value),
                Err(error) => settle_effect(error, definition.risk),
            };
            // When even connecting failed, the connection manager keeps trying
            // in the background, and another connection is the better choice.
            let reached = trail.attempts > before;
            let may_repeat = reached && trail.attempts - already < definition.retry.max_attempts;
            let next = what_next(&error, definition, may_repeat, context);
            if !matches!(next, Next::SameAdapter) {
                return Err((error, next));
            }
            let pause = async {
                tokio::time::sleep(PAUSE_BEFORE_RETRY).await;
                Ok(())
            };
            if let Err(stopped) = context.limit(Effect::None, pause).await {
                return Err((stopped, Next::GiveUp));
            }
        }
    }

    async fn attempt(
        &self,
        profile: &ConnectionProfile,
        definition: &OperationDefinition,
        input: &Value,
        context: &RunContext,
        trail: &mut Trail,
    ) -> Result<Value> {
        let max_age = definition.risk.changes_site().then_some(FRESH_FOR_CHANGES);
        let session = context
            .limit(Effect::None, self.connections.session(profile.id, max_age))
            .await?;

        let result = async {
            self.check_ready(&session, definition, context).await?;
            trail.adapter = Some(profile.kind.clone());
            trail.attempts += 1;
            let work = session.run(&definition.id, input.clone(), context);
            let value = if definition.stops_itself {
                work.await?
            } else {
                context
                    .limit(interrupted_effect(definition.risk), work)
                    .await?
            };
            definition.check_output(&value).map_err(|_| {
                WpKeepError::new(
                    ErrorCode::InvalidResponse,
                    interrupted_effect(definition.risk),
                    "The site sent an answer WPKeep doesn't understand.",
                )
            })?;
            Ok(value)
        }
        .await;

        if let Err(error) = &result {
            learn(&session, profile, definition, error);
            self.connections
                .report_failure(profile.id, &session, error)
                .await;
        }
        result
    }

    async fn check_ready(
        &self,
        session: &Session,
        definition: &OperationDefinition,
        context: &RunContext,
    ) -> Result<()> {
        let (mut state, mut reason) = readiness(session, definition);
        // "Unavailable" passes with time, so it is worth asking again.
        if matches!(
            state,
            CapabilityState::Unverified | CapabilityState::Unavailable
        ) {
            let needed: Vec<_> = definition
                .requires
                .iter()
                .filter_map(|needed| OperationId::try_from(needed.as_str().to_owned()).ok())
                .collect();
            probe(session, &needed, context).await?;
            (state, reason) = readiness(session, definition);
        }
        let (code, fallback) = match state {
            CapabilityState::Supported => return Ok(()),
            CapabilityState::Denied => (
                ErrorCode::PermissionDenied,
                "This account isn't allowed to do this.",
            ),
            CapabilityState::Unsupported => {
                (ErrorCode::Unsupported, "This connection can't do this.")
            }
            CapabilityState::Unavailable | CapabilityState::Unverified => (
                ErrorCode::Unsupported,
                "This connection can't do this right now.",
            ),
        };
        Err(WpKeepError::harmless(
            code,
            reason.unwrap_or_else(|| fallback.to_owned()),
        ))
    }

    fn candidates<'a>(
        &self,
        snapshot: &'a SiteSnapshot,
        operation: &OperationId,
    ) -> Vec<&'a ConnectionProfile> {
        let order = &snapshot.site.adapter_order;
        let mut candidates: Vec<_> = snapshot
            .profiles
            .iter()
            .filter(|profile| profile.enabled && self.connections.handles(&profile.kind, operation))
            .collect();
        candidates.sort_by_key(|profile| {
            order
                .iter()
                .position(|kind| *kind == profile.kind)
                .unwrap_or(order.len())
        });
        candidates
    }

    fn definition(&self, operation: &OperationId, input: &Value) -> Result<&OperationDefinition> {
        let definition = self.registry.get(operation).ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This version of WPKeep doesn't know this action.",
            )
        })?;
        definition.check_input(input).map_err(|problem| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                format!("This request isn't valid: {problem}."),
            )
        })?;
        Ok(definition)
    }

    fn turn(&self, site: SiteId) -> Arc<RwLock<()>> {
        self.turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(site)
            .or_default()
            .clone()
    }
}

fn new_record(id: RunId, site: &Site, operation: &OperationId) -> OperationRun {
    OperationRun {
        id,
        site_id: site.id,
        site_name: site.name.clone(),
        operation: operation.clone(),
        adapter: None,
        state: RunState::Running,
        error: None,
        started_at: OffsetDateTime::now_utc(),
        ended_at: None,
    }
}

fn close_record<T>(run: &mut OperationRun, result: &Result<T>) {
    run.ended_at = Some(OffsetDateTime::now_utc());
    run.error = result.as_ref().err().map(|error| error.code);
    run.state = match run.error {
        None => RunState::Succeeded,
        Some(ErrorCode::OutcomeUnknown) => RunState::OutcomeUnknown,
        Some(ErrorCode::Cancelled) => RunState::Cancelled,
        Some(_) => RunState::Failed,
    };
}

fn allow(site: &Site, risk: Risk) -> Result<()> {
    if site.paused {
        return Err(WpKeepError::harmless(
            ErrorCode::PolicyBlocked,
            "This site is paused.",
        ));
    }
    if !site.policy.allows(risk) {
        return Err(WpKeepError::harmless(
            ErrorCode::PolicyBlocked,
            "This is blocked by your site settings.",
        )
        .with_action(UserAction::ChangePolicy));
    }
    Ok(())
}

/// Puts the effect in terms of the operation. A read changes nothing however
/// it ends, and a change that may have happened has an unknown outcome.
fn settle_effect(mut error: WpKeepError, risk: Risk) -> WpKeepError {
    if !risk.changes_site() {
        error.effect = Effect::None;
    } else if error.effect == Effect::Unknown {
        error.code = ErrorCode::OutcomeUnknown;
        "WPKeep lost contact before the site answered. The change may or may not have happened."
            .clone_into(&mut error.message);
    }
    error
}

fn what_next(
    error: &WpKeepError,
    definition: &OperationDefinition,
    may_repeat: bool,
    context: &RunContext,
) -> Next {
    let out_of_time = Instant::now() >= context.deadline || context.cancel.is_cancelled();
    if out_of_time || error.effect != Effect::None {
        Next::GiveUp
    } else if may_repeat && error.may_try_again(definition.retry.safe_to_repeat) {
        Next::SameAdapter
    } else if matches!(
        error.code.category(),
        ErrorCategory::Input | ErrorCategory::Local | ErrorCategory::Outcome
    ) {
        // Another connection would fail for the same reason.
        Next::GiveUp
    } else {
        Next::OtherAdapter
    }
}

/// A refusal in real use counts for more than an earlier probe.
fn learn(
    session: &Session,
    profile: &ConnectionProfile,
    definition: &OperationDefinition,
    error: &WpKeepError,
) {
    let state = match error.code {
        ErrorCode::PermissionDenied if definition.refused_one_by_one => return,
        ErrorCode::PermissionDenied | ErrorCode::NotGranted => CapabilityState::Denied,
        ErrorCode::Unsupported => CapabilityState::Unsupported,
        _ => return,
    };
    let Ok(capability) = CapabilityId::try_from(String::from(definition.id.clone())) else {
        return;
    };
    session.with_capabilities(|known| {
        if known.state_for(&capability, &profile.kind) == CapabilityState::Supported {
            known.record(CapabilityReport {
                capability,
                adapter: profile.kind.clone(),
                state,
                reason: Some(error.message.clone()),
                checked_at: OffsetDateTime::now_utc(),
            });
        }
    });
}

/// One site, as features see it.
pub struct SiteConnection {
    dispatcher: Arc<Dispatcher>,
    site: SiteId,
}

#[async_trait]
impl Connection for SiteConnection {
    fn site_id(&self) -> SiteId {
        self.site
    }

    fn status(&self) -> ConnectionStatus {
        // A removed site is as good as paused: nothing connects to it.
        self.dispatcher
            .connections
            .site(self.site)
            .map_or(ConnectionStatus::Paused, |snapshot| snapshot.status)
    }

    fn capabilities(&self) -> CapabilitySet {
        self.dispatcher.get(self.site)
    }

    async fn execute_raw(
        &self,
        operation: &OperationId,
        input: Value,
        options: ExecuteOptions,
    ) -> Outcome<Value> {
        self.dispatcher
            .execute(self.site, operation, input, options)
            .await
    }
}
