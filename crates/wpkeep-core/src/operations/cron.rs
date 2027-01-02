//! WordPress's own scheduled tasks, which it calls cron events.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use super::catalog::{NoInput, READ_LIMIT, READ_RETRY, short_text};
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

/// How many overdue tasks an answer names. Broken sites can have thousands.
pub const MOST_NAMED_TASKS: usize = 50;

/// Which scheduled tasks are overdue. Runs none of them.
pub struct CronStatus;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct CronStatusOutput {
    /// Whether `DISABLE_WP_CRON` keeps visits from starting tasks. Nothing if
    /// the site's settings can't be read.
    pub disabled: Option<bool>,
    /// Where WordPress itself is, which can be a folder below the home page.
    pub address: Option<String>,
    /// All tasks, overdue or not.
    pub scheduled: u32,
    pub overdue: u32,
    /// The longest overdue first, and not more than [`MOST_NAMED_TASKS`].
    pub overdue_tasks: Vec<CronTask>,
    /// When the next task is due that isn't overdue.
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
    pub next_at: Option<OffsetDateTime>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct CronTask {
    /// WordPress's name for it, such as `wp_version_check`.
    pub hook: String,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "typescript", ts(type = "string"))]
    pub due_at: OffsetDateTime,
}

impl Validate for CronStatusOutput {
    fn validate(&self) -> Result<(), String> {
        if let Some(address) = &self.address {
            short_text("address", address, 2000)?;
        }
        if self.overdue_tasks.len() > MOST_NAMED_TASKS {
            return Err("too many tasks".to_owned());
        }
        self.overdue_tasks
            .iter()
            .try_for_each(|task| short_text("task", &task.hook, 255))
    }
}

impl Operation for CronStatus {
    type Input = NoInput;
    type Output = CronStatusOutput;

    const ID: OperationId = OperationId::from_static("cron.status");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("cron.status")]
    }
}

/// How often WPKeep has a site run its overdue tasks by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct CronSettings {
    /// In minutes. Nothing if only the user starts them.
    pub every: Option<u16>,
}

impl Validate for CronSettings {
    fn validate(&self) -> Result<(), String> {
        // Less often than this is no help, and more often is a burden.
        match self.every {
            Some(minutes) if !(5..=24 * 60).contains(&minutes) => {
                Err("choose between 5 minutes and a day".to_owned())
            }
            _ => Ok(()),
        }
    }
}

/// Lets WordPress run the tasks that are overdue. WPKeep asks for it at the
/// site's public address first, and uses a connection only if that is refused.
pub struct CronRun;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CronRunOutput {
    /// The address answered. WordPress doesn't say whether it ran anything.
    Asked,
    /// The address was still busy when WPKeep stopped waiting.
    Working,
    /// A connection ran all that was overdue.
    Ran,
    /// WordPress's lock was set, by another run or by one that crashed.
    Locked,
}

impl Validate for CronRunOutput {}

impl Operation for CronRun {
    type Input = NoInput;
    type Output = CronRunOutput;

    const ID: OperationId = OperationId::from_static("cron.run");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    /// Over a connection, a task is cut off when the time is up.
    const TIMEOUT: Duration = Duration::from_secs(10 * 60);
    const RETRY: RetryPolicy = RetryPolicy {
        max_attempts: 1,
        safe_to_repeat: false,
    };
    const RECONCILE: Option<OperationId> = Some(CronStatus::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("cron.run")]
    }
}
