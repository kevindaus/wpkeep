use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::SiteBackupInput;
use crate::contracts::{
    BackupId, CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate,
};

/// Sending a big site over a slow line takes hours.
const RESTORE_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The phase in which the site itself changes. Until an adapter reports it,
/// the restore can be cancelled and nothing has happened. After that it runs
/// to its end.
pub const RESTORE_BEGINS: &str = "Putting the site back.";

/// Puts a site back to how the [`BackupSource`](crate::contracts::BackupSource)
/// of the run has it.
pub struct SiteRestore;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteRestoreInput {
    pub backup: BackupId,
    /// What the backup was asked to copy. What it left out stays on the site
    /// as it is.
    pub copied: SiteBackupInput,
    /// How much the backup holds, before compression.
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRestoreOutput {}

impl Validate for SiteRestoreInput {
    fn validate(&self) -> Result<(), String> {
        self.copied.validate()
    }
}

impl Validate for SiteRestoreOutput {}

impl Operation for SiteRestore {
    type Input = SiteRestoreInput;
    type Output = SiteRestoreOutput;

    const ID: OperationId = OperationId::from_static("site.restore");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Destructive;
    const TIMEOUT: Duration = RESTORE_LIMIT;
    // The same backup always leads to the same site, but only the user decides
    // to try again.
    const RETRY: RetryPolicy = RetryPolicy {
        max_attempts: 1,
        safe_to_repeat: true,
    };
    const STOPS_ITSELF: bool = true;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("site.restore")]
    }
}
