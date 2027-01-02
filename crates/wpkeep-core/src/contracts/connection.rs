use std::{fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    AdapterKind, BackupSink, BackupSource, CapabilitySet, ErrorCode, FileHistory, FileSink,
    FileSource, Operation, OperationId, ProgressListener, Result, RunId, SiteId, WpKeepError,
    interrupted_effect,
};

/// Where a site stands, taking all of its adapters together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus {
    Registered,
    Testing,
    Ready,
    Degraded,
    Offline,
    ActionNeeded,
    Paused,
}

/// A result together with how it came about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome<T> {
    pub result: Result<T>,
    pub meta: RunMeta,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunMeta {
    pub run_id: RunId,
    /// Empty when no adapter was tried.
    pub adapter: Option<AdapterKind>,
    pub attempts: u32,
    pub duration: Duration,
}

/// Proof that the user agreed to one exact action.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConfirmationToken(pub String);

impl fmt::Debug for ConfirmationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConfirmationToken(hidden)")
    }
}

/// Names the work that has a site to itself. While it does, every other change
/// is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldId(pub u64);

#[derive(Clone, Default)]
pub struct ExecuteOptions {
    /// May shorten the operation's own limit. It cannot extend it.
    pub timeout: Option<Duration>,
    pub cancel: CancellationToken,
    pub on_progress: Option<ProgressListener>,
    pub confirmation: Option<ConfirmationToken>,
    /// For the work that has the site to itself. See [`HoldId`].
    pub hold: Option<HoldId>,
    /// Where a backup goes. Nothing for every other operation.
    pub backup: Option<Arc<dyn BackupSink>>,
    /// What a restore puts back. Nothing for every other operation.
    pub restore: Option<Arc<dyn BackupSource>>,
    /// Where a downloaded file goes. Nothing for every other operation.
    pub download: Option<Arc<dyn FileSink>>,
    /// The file to upload. Nothing for every other operation.
    pub upload: Option<Arc<dyn FileSource>>,
    /// Where old files go before a change.
    pub history: Option<Arc<dyn FileHistory>>,
}

/// One registered site. Features receive this and nothing below it.
#[async_trait]
pub trait Connection: Send + Sync {
    fn site_id(&self) -> SiteId;
    fn status(&self) -> ConnectionStatus;
    fn capabilities(&self) -> CapabilitySet;

    /// Runs an operation by name. Prefer [`ConnectionExt::execute`].
    async fn execute_raw(
        &self,
        operation: &OperationId,
        input: Value,
        options: ExecuteOptions,
    ) -> Outcome<Value>;
}

/// Adds the typed form of `execute` to every [`Connection`].
#[async_trait]
pub trait ConnectionExt: Connection {
    async fn execute<O: Operation>(
        &self,
        input: O::Input,
        options: ExecuteOptions,
    ) -> Outcome<O::Output> {
        let raw = match serde_json::to_value(&input) {
            Ok(input) => self.execute_raw(&O::ID, input, options).await,
            Err(error) => {
                return Outcome {
                    result: Err(WpKeepError::harmless(
                        ErrorCode::InvalidInput,
                        format!("This request can't be sent: {error}."),
                    )),
                    meta: RunMeta {
                        run_id: RunId::random(),
                        adapter: None,
                        attempts: 0,
                        duration: Duration::ZERO,
                    },
                };
            }
        };
        let result = raw.result.and_then(|value| {
            serde_json::from_value(value).map_err(|_| {
                WpKeepError::new(
                    ErrorCode::InvalidResponse,
                    interrupted_effect(O::RISK),
                    "The site sent an answer WPKeep doesn't understand.",
                )
            })
        });
        Outcome {
            result,
            meta: raw.meta,
        }
    }
}

impl<C: Connection + ?Sized> ConnectionExt for C {}
