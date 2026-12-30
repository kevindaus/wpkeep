use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

const READ_LIMIT: Duration = Duration::from_secs(30);
const READ_RETRY: RetryPolicy = RetryPolicy {
    max_attempts: 3,
    safe_to_repeat: true,
};
const MOST_PLUGINS: usize = 2000;
const MOST_THEMES: usize = 2000;

/// For operations that need nothing from the caller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoInput {}

impl Validate for NoInput {}

/// Which versions a site runs.
pub struct SystemInfo;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct SystemInfoOutput {
    pub wordpress_version: String,
    pub php_version: String,
    pub php_source: PhpSource,
    pub multisite: bool,
}

/// Which PHP the version belongs to. A server can use one for the website and
/// another for commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PhpSource {
    Website,
    CommandLine,
}

impl Validate for SystemInfoOutput {
    fn validate(&self) -> Result<(), String> {
        short_text("WordPress version", &self.wordpress_version, 32)?;
        short_text("PHP version", &self.php_version, 64)
    }
}

impl Operation for SystemInfo {
    type Input = NoInput;
    type Output = SystemInfoOutput;

    const ID: OperationId = OperationId::from_static("system.info");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("system.info")]
    }
}

/// The plugins that are installed on a site. Must-use plugins and drop-ins are
/// left out, because they can't be switched on, off or updated.
pub struct PluginsList;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PluginsListOutput {
    pub plugins: Vec<Plugin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Plugin {
    /// How WordPress names it, such as `akismet/akismet.php`.
    pub file: String,
    pub name: String,
    pub version: String,
    pub active: bool,
    pub update: Option<String>,
}

impl Validate for PluginsListOutput {
    fn validate(&self) -> Result<(), String> {
        if self.plugins.len() > MOST_PLUGINS {
            return Err("too many plugins".to_owned());
        }
        for plugin in &self.plugins {
            short_text("plugin file", &plugin.file, 255)?;
            short_text("plugin name", &plugin.name, 255)?;
            // Some plugins leave their version empty.
            if !plugin.version.is_empty() {
                short_text("plugin version", &plugin.version, 64)?;
            }
            if let Some(update) = &plugin.update {
                short_text("plugin update", update, 64)?;
            }
        }
        Ok(())
    }
}

impl Operation for PluginsList {
    type Input = NoInput;
    type Output = PluginsListOutput;

    const ID: OperationId = OperationId::from_static("plugins.list");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("plugins.list")]
    }
}

/// The themes that are installed on a site.
pub struct ThemesList;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ThemesListOutput {
    pub themes: Vec<Theme>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Theme {
    /// The folder, which is how WordPress names it, such as `astra`.
    pub folder: String,
    pub name: String,
    pub version: String,
    pub state: ThemeState,
    pub update: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ThemeState {
    Active,
    /// The active theme builds on this one, so the site needs both.
    Parent,
    Inactive,
}

impl Validate for ThemesListOutput {
    fn validate(&self) -> Result<(), String> {
        if self.themes.len() > MOST_THEMES {
            return Err("too many themes".to_owned());
        }
        for theme in &self.themes {
            short_text("theme folder", &theme.folder, 255)?;
            short_text("theme name", &theme.name, 255)?;
            if !theme.version.is_empty() {
                short_text("theme version", &theme.version, 64)?;
            }
            if let Some(update) = &theme.update {
                short_text("theme update", update, 64)?;
            }
        }
        Ok(())
    }
}

impl Operation for ThemesList {
    type Input = NoInput;
    type Output = ThemesListOutput;

    const ID: OperationId = OperationId::from_static("themes.list");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("themes.list")]
    }
}

fn short_text(what: &str, text: &str, longest: usize) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > longest || text.chars().any(char::is_control) {
        Err(format!("{what} is not usable"))
    } else {
        Ok(())
    }
}
