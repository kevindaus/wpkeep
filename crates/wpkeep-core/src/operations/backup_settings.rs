use serde::{Deserialize, Serialize};

use super::{BackupScope, SiteBackupInput};
use crate::contracts::Validate;

const MINUTES_IN_A_DAY: u16 = 24 * 60;
const MOST_TO_KEEP: u32 = 1000;
const USUALLY_KEPT: u32 = 7;

/// How a site is backed up: what is copied, when, and how many stay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct BackupSettings {
    pub scope: BackupScope,
    /// Folders inside `wp-content`. A `*` stands for any text.
    pub leave_out: Vec<String>,
    /// Tables of the database. A `*` stands for any text.
    pub leave_out_tables: Vec<String>,
    pub schedule: BackupSchedule,
    /// Whether WPKeep makes one before it updates a plugin or theme.
    #[serde(default = "yes")]
    pub before_update: bool,
    /// How many complete backups stay for each site. Those that the user keeps
    /// forever don't count.
    pub keep: u32,
}

const fn yes() -> bool {
    true
}

/// In this computer's own time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "every", rename_all = "snake_case", deny_unknown_fields)]
pub enum BackupSchedule {
    /// Only when the user asks for one.
    Never,
    Day {
        /// Minutes after midnight.
        at: u16,
    },
    Week {
        /// 0 is Monday.
        day: u8,
        at: u16,
    },
}

impl Default for BackupSettings {
    fn default() -> Self {
        let SiteBackupInput {
            scope,
            leave_out,
            leave_out_tables,
        } = SiteBackupInput::usual(BackupScope::Content);
        Self {
            scope,
            leave_out,
            leave_out_tables,
            schedule: BackupSchedule::Never,
            before_update: true,
            keep: USUALLY_KEPT,
        }
    }
}

impl BackupSettings {
    /// What to ask the site for.
    #[must_use]
    pub fn input(&self) -> SiteBackupInput {
        SiteBackupInput {
            scope: self.scope,
            leave_out: self.leave_out.clone(),
            leave_out_tables: self.leave_out_tables.clone(),
        }
    }
}

impl Validate for BackupSettings {
    fn validate(&self) -> Result<(), String> {
        self.input().validate()?;
        if !(1..=MOST_TO_KEEP).contains(&self.keep) {
            return Err("at least one backup must stay".to_owned());
        }
        self.schedule.validate()
    }
}

impl Validate for BackupSchedule {
    fn validate(&self) -> Result<(), String> {
        let is_a_time = match *self {
            Self::Never => true,
            Self::Day { at } => at < MINUTES_IN_A_DAY,
            Self::Week { day, at } => day < 7 && at < MINUTES_IN_A_DAY,
        };
        if is_a_time {
            Ok(())
        } else {
            Err("there is no such time".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_would_lose_every_backup_are_refused() {
        let usual = BackupSettings::default;
        assert!(usual().validate().is_ok());
        let bad = [
            BackupSettings { keep: 0, ..usual() },
            BackupSettings {
                schedule: BackupSchedule::Day { at: 1440 },
                ..usual()
            },
            BackupSettings {
                schedule: BackupSchedule::Week { day: 7, at: 0 },
                ..usual()
            },
            BackupSettings {
                leave_out: vec!["../x".to_owned()],
                ..usual()
            },
        ];
        for settings in bad {
            assert!(settings.validate().is_err(), "{settings:?}");
        }
    }
}
