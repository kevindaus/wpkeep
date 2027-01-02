use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{
    NoInput,
    catalog::{PluginsList, ThemesList, argument, short_text},
};
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

/// Sending a big plugin over a slow line takes a while.
const PUT_BACK_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Puts the files of one plugin back to how the
/// [`BackupSource`](crate::contracts::BackupSource) of the run has them. The
/// database stays as it is.
pub struct PluginsPutBack;

/// The same for a theme.
pub struct ThemesPutBack;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutBackInput {
    /// The plugin's file or the theme's folder.
    pub name: String,
    /// The version in the backup. Empty if it doesn't give one.
    pub version: String,
}

impl PutBackInput {
    /// What to replace in the folder of all plugins or themes: a folder, or
    /// the file of a plugin that has no folder.
    #[must_use]
    pub fn item(&self) -> &str {
        self.name.split('/').next().unwrap_or_default()
    }
}

impl Validate for PutBackInput {
    fn validate(&self) -> Result<(), String> {
        argument("name", &self.name)?;
        if self
            .name
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err("name is not usable".to_owned());
        }
        if !self.version.is_empty() {
            short_text("version", &self.version, 64)?;
        }
        Ok(())
    }
}

/// The same files always come out of the same backup.
const REPEATABLE: RetryPolicy = RetryPolicy {
    max_attempts: 1,
    safe_to_repeat: true,
};

impl Operation for PluginsPutBack {
    type Input = PutBackInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("plugins.put_back");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = PUT_BACK_LIMIT;
    const RETRY: RetryPolicy = REPEATABLE;
    const RECONCILE: Option<OperationId> = Some(PluginsList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("plugins.put_back")]
    }
}

impl Operation for ThemesPutBack {
    type Input = PutBackInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("themes.put_back");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = PUT_BACK_LIMIT;
    const RETRY: RetryPolicy = REPEATABLE;
    const RECONCILE: Option<OperationId> = Some(ThemesList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("themes.put_back")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_plugin_or_theme_can_be_meant() {
        let input = |name: &str| PutBackInput {
            name: name.to_owned(),
            version: String::new(),
        };
        for (name, item) in [("a/b.php", "a"), ("hello.php", "hello.php")] {
            assert!(input(name).validate().is_ok());
            assert_eq!(input(name).item(), item);
        }
        for name in ["", "..", "../a", "a/../b", "/etc", "a//b", "./a", "-rf"] {
            assert!(input(name).validate().is_err(), "{name}");
        }
    }
}
