use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

/// A big site over a slow line takes hours. An adapter gives up much sooner
/// when nothing arrives any more.
const BACKUP_LIMIT: Duration = Duration::from_secs(12 * 60 * 60);
const MOST_LEFT_OUT: usize = 200;

/// Folders inside `wp-content` that a backup normally leaves out: caches, what
/// WordPress downloads for updates, and the copies of other backup plugins.
pub const USUALLY_LEFT_OUT: &[&str] = &[
    "ai1wm-backups",
    "backup-db",
    "backups-dup-lite",
    "backups-dup-pro",
    "backuply",
    "cache",
    "et-cache",
    "litespeed",
    "updraft",
    "upgrade",
    "upgrade-temp-backup",
    "uploads/backupbuddy_backups",
    "uploads/backwpup-*",
    "uploads/cache",
    "uploads/wp-staging",
    "wflogs",
    "wpvividbackups",
];

/// Copies a site to the [`BackupSink`](crate::contracts::BackupSink) of the
/// run. It changes nothing on the site.
pub struct SiteBackup;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BackupScope {
    Database,
    /// The database and `wp-content`.
    Content,
    /// The database and the whole site folder.
    Everything,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteBackupInput {
    pub scope: BackupScope,
    /// Folders inside `wp-content`. A `*` stands for any text.
    pub leave_out: Vec<String>,
    /// Tables of the database. A `*` stands for any text.
    pub leave_out_tables: Vec<String>,
}

impl SiteBackupInput {
    #[must_use]
    pub fn usual(scope: BackupScope) -> Self {
        Self {
            scope,
            leave_out: USUALLY_LEFT_OUT.iter().map(|&s| s.to_owned()).collect(),
            leave_out_tables: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteBackupOutput {
    /// Files that the site changed while they were copied.
    pub changed_files: u32,
}

impl Validate for SiteBackupInput {
    fn validate(&self) -> Result<(), String> {
        if self.leave_out.len().max(self.leave_out_tables.len()) > MOST_LEFT_OUT {
            return Err("too much is left out".to_owned());
        }
        let is_table = |name: &String| {
            (1..=64).contains(&name.len())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '-' | '*'))
                // Without the tables themselves, there is no backup.
                && name.chars().any(|c| c.is_ascii_alphanumeric())
        };
        if !self.leave_out_tables.iter().all(is_table) {
            return Err("a table name has letters, digits and _ only".to_owned());
        }
        let is_inside = |path: &String| {
            path.chars().count() <= 255
                && !path.chars().any(char::is_control)
                && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
        };
        if self.leave_out.iter().all(is_inside) {
            Ok(())
        } else {
            Err("a folder to leave out must be inside wp-content".to_owned())
        }
    }
}

impl Validate for SiteBackupOutput {}

impl Operation for SiteBackup {
    type Input = SiteBackupInput;
    type Output = SiteBackupOutput;

    const ID: OperationId = OperationId::from_static("site.backup");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Sensitive;
    const TIMEOUT: Duration = BACKUP_LIMIT;
    // The part that was already written can't be taken back.
    const RETRY: RetryPolicy = RetryPolicy {
        max_attempts: 1,
        safe_to_repeat: true,
    };

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("site.backup")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_inside_the_site_can_be_left_out() {
        assert!(
            SiteBackupInput::usual(BackupScope::Content)
                .validate()
                .is_ok()
        );
        for bad in ["", "/etc", "../x", "a//b", "a/../..", "a\nb", "a/"] {
            let input = SiteBackupInput {
                scope: BackupScope::Content,
                leave_out: vec![bad.to_owned()],
                leave_out_tables: Vec::new(),
            };
            assert!(input.validate().is_err(), "{bad:?}");
        }
        let tables = |name: &str| SiteBackupInput {
            leave_out_tables: vec![name.to_owned()],
            ..SiteBackupInput::usual(BackupScope::Content)
        };
        assert!(tables("*_actionscheduler_logs").validate().is_ok());
        for bad in ["", "*", "a,b", "a b", "a.b"] {
            assert!(tables(bad).validate().is_err(), "{bad:?}");
        }
    }
}
