use serde::{Deserialize, Serialize};

use super::BackupSchedule;
use crate::contracts::Validate;

const MOST_LEFT_OUT: usize = 1000;
const LONGEST_NAME: usize = 255;

/// Plugins come first and WordPress last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum UpdateKind {
    Plugin,
    Theme,
    Wordpress,
}

/// Which newer versions of WordPress to install.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WordpressReleases {
    None,
    /// Those that repair a release, such as from 7.0 to 7.0.1.
    Small,
    All,
}

/// What WPKeep updates on a site by itself, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct UpdateSettings {
    pub plugins: bool,
    pub themes: bool,
    pub wordpress: WordpressReleases,
    pub schedule: BackupSchedule,
    /// Plugins and themes that only the user updates.
    pub never: Vec<LeftOut>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct LeftOut {
    pub kind: UpdateKind,
    /// The plugin's file or the theme's folder.
    pub name: String,
    /// What the user calls it.
    pub label: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            plugins: true,
            themes: true,
            wordpress: WordpressReleases::Small,
            schedule: BackupSchedule::Never,
            never: Vec::new(),
        }
    }
}

impl UpdateSettings {
    #[must_use]
    pub fn leaves_out(&self, kind: UpdateKind, name: &str) -> bool {
        self.never
            .iter()
            .any(|one| one.kind == kind && one.name == name)
    }
}

impl Validate for UpdateSettings {
    fn validate(&self) -> Result<(), String> {
        let is_a_name = |text: &str| !text.is_empty() && text.len() <= LONGEST_NAME;
        let can_be_left_out = |one: &LeftOut| {
            one.kind != UpdateKind::Wordpress && is_a_name(&one.name) && is_a_name(&one.label)
        };
        if self.never.len() > MOST_LEFT_OUT || !self.never.iter().all(can_be_left_out) {
            return Err("the list of what is never updated isn't valid".to_owned());
        }
        self.schedule.validate()
    }
}

/// Whether both belong to one release of WordPress. Going from 7.0 to 7.1 can
/// be more than a plugin is ready for.
#[must_use]
pub fn is_small_release(from: &str, to: &str) -> bool {
    let release = |version: &str| {
        let mut parts = version.split(['.', '-']).map(str::to_owned);
        (parts.next(), parts.next())
    };
    release(from) == release(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_number_makes_a_small_release() {
        for (from, to, small) in [
            ("7.0", "7.0.1", true),
            ("7.0.1", "7.0.2", true),
            ("7.0.1", "7.1", false),
            ("6.9", "7.0", false),
            ("7.0", "7.0-RC1", true),
        ] {
            assert_eq!(is_small_release(from, to), small, "{from} {to}");
        }
    }

    #[test]
    fn settings_start_off_and_are_checked() {
        let usual = UpdateSettings::default();
        assert_eq!(usual.schedule, BackupSchedule::Never);
        assert!(usual.validate().is_ok());
        let left_out = |kind, name: &str| UpdateSettings {
            never: vec![LeftOut {
                kind,
                name: name.to_owned(),
                label: "A".to_owned(),
            }],
            ..UpdateSettings::default()
        };
        let shop = left_out(UpdateKind::Plugin, "shop/shop.php");
        assert!(shop.validate().is_ok());
        assert!(shop.leaves_out(UpdateKind::Plugin, "shop/shop.php"));
        assert!(!shop.leaves_out(UpdateKind::Theme, "shop/shop.php"));
        assert!(left_out(UpdateKind::Plugin, "").validate().is_err());
        assert!(left_out(UpdateKind::Wordpress, "x").validate().is_err());
        let late = UpdateSettings {
            schedule: BackupSchedule::Day { at: 1440 },
            ..usual
        };
        assert!(late.validate().is_err());
    }
}
