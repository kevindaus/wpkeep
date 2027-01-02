use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    future::Future,
    sync::Arc,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{
    AdapterKind, AgentInstaller, Authentication, BackupSink, BackupSource, CapabilityReport,
    ConnectionProfile, Effect, ErrorCode, FileHistory, FileSink, FileSource, InstallationIdentity,
    OperationId, Result, Risk, RunId, SecretBytes, WpKeepError,
};

/// Speaks one protocol. Adapters never call each other and never ask the user
/// anything.
#[async_trait]
pub trait Adapter: Send + Sync {
    fn kind(&self) -> AdapterKind;

    /// Every operation this adapter has a handler for.
    fn handles(&self) -> &BTreeSet<OperationId>;

    /// Checks settings before they are saved, without contacting anything.
    fn check_settings(&self, _settings: &BTreeMap<String, String>) -> Result<()> {
        Ok(())
    }

    /// Connects and authenticates. It fails only with a network, trust,
    /// authentication, credential, capability or input error, and never after
    /// changing the site.
    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>>;

    /// Makes a private key that [`Self::open_with_new_key`] can set up.
    fn new_key(&self) -> Result<SecretBytes> {
        Err(no_key_setup())
    }

    /// Logs in once with a password, adds the public half of a key to the
    /// account, and then connects with that key. Adding a key that is already
    /// there changes nothing.
    async fn open_with_new_key(
        &self,
        _profile: &ConnectionProfile,
        _setup: KeySetup,
        _context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        Err(no_key_setup())
    }
}

/// What it takes to replace a password with a key.
#[derive(Debug)]
pub struct KeySetup {
    pub password: SecretBytes,
    pub key: SecretBytes,
}

fn no_key_setup() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::Unsupported,
        "This kind of connection can't set up a key.",
    )
}

/// An open connection to one site.
#[async_trait]
pub trait AdapterSession: Send + Sync {
    /// Asks which installation this is.
    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity>;

    /// Reports on exactly the operations asked about. It only reads.
    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>>;

    /// Runs an operation. An error must state honestly what may have changed.
    async fn run(
        &self,
        operation: &OperationId,
        input: Value,
        context: &RunContext,
    ) -> Result<Value>;

    /// Settings that the user left empty and the session found by itself. They
    /// are saved once the connection works.
    fn found_settings(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    /// For a session that can put the agent on its site.
    fn installer(&self) -> Option<&dyn AgentInstaller> {
        None
    }

    /// Safe to call more than once.
    async fn close(&self);
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub phase: String,
    pub done: Option<u64>,
    pub total: Option<u64>,
}

pub type ProgressListener = Arc<dyn Fn(Progress) + Send + Sync>;

/// The limits and identity of one run.
#[derive(Clone)]
pub struct RunContext {
    pub run_id: RunId,
    pub deadline: Instant,
    pub cancel: CancellationToken,
    pub on_progress: Option<ProgressListener>,
    /// Where a backup goes. Nothing for every other operation.
    pub backup: Option<Arc<dyn BackupSink>>,
    /// What a restore puts back. Nothing for every other operation.
    pub restore: Option<Arc<dyn BackupSource>>,
    /// Where a downloaded file goes. Nothing for every other operation.
    pub download: Option<Arc<dyn FileSink>>,
    /// The file to upload. Nothing for every other operation.
    pub upload: Option<Arc<dyn FileSource>>,
    /// Where old files go before a change. An adapter that finds none here
    /// changes no file.
    pub history: Option<Arc<dyn FileHistory>>,
}

impl RunContext {
    #[must_use]
    pub fn new(run_id: RunId, deadline: Instant) -> Self {
        Self {
            run_id,
            deadline,
            cancel: CancellationToken::new(),
            on_progress: None,
            backup: None,
            restore: None,
            download: None,
            upload: None,
            history: None,
        }
    }

    /// Runs `work` until it finishes, the user cancels, or time runs out.
    ///
    /// `interrupted` says what may have changed if the work is stopped
    /// part-way. Work that never starts always reports [`Effect::None`].
    pub async fn limit<T>(
        &self,
        interrupted: Effect,
        work: impl Future<Output = Result<T>> + Send,
    ) -> Result<T> {
        self.check(Effect::None)?;
        tokio::select! {
            biased;
            result = work => result,
            () = self.cancel.cancelled() => Err(cancelled(interrupted)),
            () = tokio::time::sleep_until(self.deadline) => Err(timed_out(interrupted)),
        }
    }

    fn check(&self, effect: Effect) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(cancelled(effect))
        } else if Instant::now() >= self.deadline {
            Err(timed_out(effect))
        } else {
            Ok(())
        }
    }

    /// Tells the user which step begins. The text must be WPKeep's own, with
    /// no secret and no raw output in it.
    pub fn step(&self, text: impl Into<String>) {
        self.report(Progress {
            phase: text.into(),
            done: None,
            total: None,
        });
    }

    pub fn report(&self, progress: Progress) {
        if let Some(listener) = &self.on_progress {
            listener(progress);
        }
    }
}

impl fmt::Debug for RunContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunContext")
            .field("run_id", &self.run_id)
            .field("deadline", &self.deadline)
            .finish_non_exhaustive()
    }
}

/// What an operation may have changed if it was stopped part-way.
#[must_use]
pub const fn interrupted_effect(risk: Risk) -> Effect {
    match risk {
        Risk::Read | Risk::Sensitive => Effect::None,
        Risk::Change | Risk::Destructive => Effect::Unknown,
    }
}

fn cancelled(effect: Effect) -> WpKeepError {
    WpKeepError::new(ErrorCode::Cancelled, effect, "This was cancelled.")
}

fn timed_out(effect: Effect) -> WpKeepError {
    WpKeepError::new(
        ErrorCode::OperationTimedOut,
        effect,
        "The site took too long to answer.",
    )
}

#[cfg(test)]
mod tests {
    use std::{future::pending, time::Duration};

    use super::*;

    fn context(limit: Duration) -> RunContext {
        RunContext::new(RunId::random(), Instant::now() + limit)
    }

    #[tokio::test(start_paused = true)]
    async fn work_that_never_started_changed_nothing() {
        let context = context(Duration::from_secs(1));
        context.cancel.cancel();
        let error = context
            .limit(Effect::Unknown, async { Ok(()) })
            .await
            .unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::Cancelled, Effect::None)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn work_stopped_part_way_reports_the_given_effect() {
        let timed = context(Duration::from_secs(1));
        let error = timed
            .limit(Effect::Unknown, pending::<Result<()>>())
            .await
            .unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::OperationTimedOut, Effect::Unknown)
        );

        let stopped = context(Duration::from_secs(60));
        let cancel = stopped.cancel.clone();
        let (result, ()) = tokio::join!(
            stopped.limit(Effect::Unknown, pending::<Result<()>>()),
            async move { cancel.cancel() }
        );
        let error = result.unwrap_err();
        assert_eq!(
            (error.code, error.effect),
            (ErrorCode::Cancelled, Effect::Unknown)
        );
    }
}
