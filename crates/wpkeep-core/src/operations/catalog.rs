use std::{collections::BTreeSet, time::Duration};

use serde::{Deserialize, Serialize};

use super::WordpressReleases;
use crate::contracts::{CapabilityId, Operation, OperationId, RetryPolicy, Risk, Validate};

pub(super) const READ_LIMIT: Duration = Duration::from_secs(30);
pub(super) const READ_RETRY: RetryPolicy = RetryPolicy {
    max_attempts: 3,
    safe_to_repeat: true,
};
/// Longer than an adapter lets a change run on the server. So once this has
/// passed, the change is over and a read shows how it ended.
const CHANGE_LIMIT: Duration = Duration::from_secs(300);
/// The same for an update of WordPress, which copies some thousand files.
const WORDPRESS_LIMIT: Duration = Duration::from_secs(17 * 60);
const ONCE: RetryPolicy = RetryPolicy {
    max_attempts: 1,
    safe_to_repeat: false,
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
    /// A newer WordPress, if the site knows of one. WordPress looks for it
    /// itself, about twice a day.
    pub wordpress_update: Option<String>,
    /// The newest one that only repairs the release that the site has. An
    /// agent doesn't say it.
    #[serde(default)]
    pub wordpress_small_update: Option<String>,
    /// What WordPress installs of itself without WPKeep. An agent doesn't say
    /// it.
    #[serde(default)]
    pub wordpress_updates_itself: Option<WordpressReleases>,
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
        for update in [&self.wordpress_update, &self.wordpress_small_update]
            .into_iter()
            .flatten()
        {
            short_text("WordPress update", update, 32)?;
        }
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

/// Whether WordPress starts with everything that is switched on. Other reads
/// leave plugins and themes out, so that a broken one can't stop them.
pub struct SiteCheck;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct SiteCheckOutput {
    /// Why it doesn't start, in WPKeep's own words.
    pub problem: Option<String>,
}

impl Validate for SiteCheckOutput {
    fn validate(&self) -> Result<(), String> {
        self.problem
            .as_ref()
            .map_or(Ok(()), |problem| short_text("problem", problem, 1000))
    }
}

impl Operation for SiteCheck {
    type Input = NoInput;
    type Output = SiteCheckOutput;

    const ID: OperationId = OperationId::from_static("site.check");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Read;
    const TIMEOUT: Duration = READ_LIMIT;
    const RETRY: RetryPolicy = READ_RETRY;

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("site.check")]
    }
}

/// Switches plugins on. Refuses, and changes nothing, unless each one is
/// installed and off.
pub struct PluginsActivate;

/// Switches plugins off. Refuses, and changes nothing, unless each one is on.
pub struct PluginsDeactivate;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PluginsActivateInput {
    /// How WordPress names them, such as `akismet/akismet.php`.
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PluginsDeactivateInput {
    pub files: Vec<String>,
    /// The user agreed to switch off everything, and saw this list. Refuses if
    /// the site has another active plugin by now.
    pub all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PluginsSwitchOutput {
    /// The plugins that were active before.
    pub before: Vec<String>,
}

impl Validate for PluginsActivateInput {
    fn validate(&self) -> Result<(), String> {
        plugin_files(&self.files)
    }
}

impl Validate for PluginsDeactivateInput {
    fn validate(&self) -> Result<(), String> {
        plugin_files(&self.files)
    }
}

impl Validate for PluginsSwitchOutput {
    fn validate(&self) -> Result<(), String> {
        if self.before.len() > MOST_PLUGINS {
            return Err("too many plugins".to_owned());
        }
        self.before
            .iter()
            .try_for_each(|file| short_text("plugin file", file, 255))
    }
}

impl Operation for PluginsActivate {
    type Input = PluginsActivateInput;
    type Output = PluginsSwitchOutput;

    const ID: OperationId = OperationId::from_static("plugins.activate");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(PluginsList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("plugins.activate")]
    }
}

impl Operation for PluginsDeactivate {
    type Input = PluginsDeactivateInput;
    type Output = PluginsSwitchOutput;

    const ID: OperationId = OperationId::from_static("plugins.deactivate");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(PluginsList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("plugins.deactivate")]
    }
}

/// Switches the site to another installed theme.
pub struct ThemesActivate;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ThemesActivateInput {
    pub folder: String,
    /// The active theme that the user saw. Refuses if it is another by now.
    pub instead_of: String,
}

impl Validate for ThemesActivateInput {
    fn validate(&self) -> Result<(), String> {
        argument("theme folder", &self.folder)?;
        argument("theme folder", &self.instead_of)
    }
}

impl Operation for ThemesActivate {
    type Input = ThemesActivateInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("themes.activate");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(ThemesList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("themes.activate")]
    }
}

/// Updates one plugin, active or not.
pub struct PluginsUpdate;

/// Updates one theme, active or not.
pub struct ThemesUpdate;

/// Refuses, and changes nothing, unless the site has the one version and
/// offers the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct UpdateInput {
    /// The plugin's file or the theme's folder.
    pub name: String,
    /// Empty if it doesn't give its version.
    pub from: String,
    pub to: String,
}

impl Validate for UpdateInput {
    fn validate(&self) -> Result<(), String> {
        argument("name", &self.name)?;
        if !self.from.is_empty() {
            short_text("version", &self.from, 64)?;
        }
        short_text("version", &self.to, 64)
    }
}

impl Operation for PluginsUpdate {
    type Input = UpdateInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("plugins.update");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(PluginsList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("plugins.update")]
    }
}

impl Operation for ThemesUpdate {
    type Input = UpdateInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("themes.update");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = CHANGE_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(ThemesList::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("themes.update")]
    }
}

/// Updates WordPress itself, and then its database.
pub struct WordpressUpdate;

/// Refuses, and changes nothing, unless the site has the one version and
/// offers the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WordpressUpdateInput {
    pub from: String,
    pub to: String,
}

impl Validate for WordpressUpdateInput {
    fn validate(&self) -> Result<(), String> {
        for version in [&self.from, &self.to] {
            short_text("version", version, 32)?;
            // Words such as "nightly" mean something else to WP-CLI.
            let is_version = version.starts_with(|first: char| first.is_ascii_digit())
                && version
                    .chars()
                    .all(|one| one.is_ascii_alphanumeric() || ".-".contains(one));
            if !is_version {
                return Err("version is not usable".to_owned());
            }
        }
        Ok(())
    }
}

impl Operation for WordpressUpdate {
    type Input = WordpressUpdateInput;
    type Output = NoInput;

    const ID: OperationId = OperationId::from_static("wordpress.update");
    const VERSION: u32 = 1;
    const RISK: Risk = Risk::Change;
    const TIMEOUT: Duration = WORDPRESS_LIMIT;
    const RETRY: RetryPolicy = ONCE;
    const RECONCILE: Option<OperationId> = Some(SystemInfo::ID);

    fn requires() -> Vec<CapabilityId> {
        vec![CapabilityId::from_static("wordpress.update")]
    }
}

fn plugin_files(files: &[String]) -> Result<(), String> {
    if files.is_empty() || files.len() > MOST_PLUGINS {
        return Err("name at least one plugin, and not too many".to_owned());
    }
    let different: BTreeSet<_> = files.iter().collect();
    if different.len() != files.len() {
        return Err("a plugin is named twice".to_owned());
    }
    files
        .iter()
        .try_for_each(|file| argument("plugin file", file))
}

/// A name that an adapter may pass to a program. One that starts with a hyphen
/// would be read as an option.
pub(super) fn argument(what: &str, text: &str) -> Result<(), String> {
    short_text(what, text, 255)?;
    if text.starts_with('-') {
        return Err(format!("{what} is not usable"));
    }
    Ok(())
}

pub(super) fn short_text(what: &str, text: &str, longest: usize) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > longest || text.chars().any(char::is_control) {
        Err(format!("{what} is not usable"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_names_its_plugins_exactly() {
        let refused = |files: &[&str]| {
            let files = files.iter().map(|file| (*file).to_owned()).collect();
            PluginsActivateInput { files }.validate().is_err()
        };
        assert!(!refused(&["a/a.php", "hello.php"]));
        for files in [
            &[][..],
            &["a/a.php", "a/a.php"],
            &["--exec=phpinfo();"],
            &["a\nb.php"],
            &[""],
        ] {
            assert!(refused(files), "{files:?}");
        }
        let theme = |folder: &str| ThemesActivateInput {
            folder: folder.to_owned(),
            instead_of: "astra".to_owned(),
        };
        assert!(theme("hello-elementor").validate().is_ok());
        assert!(theme("--all").validate().is_err());

        let update = |name: &str, from: &str, to: &str| {
            let [name, from, to] = [name, from, to].map(str::to_owned);
            UpdateInput { name, from, to }.validate()
        };
        assert!(update("a/a.php", "", "2.0").is_ok());
        assert!(update("a/a.php", "1.0", "").is_err());
        assert!(update("--all", "1.0", "2.0").is_err());

        let wordpress = |from: &str, to: &str| {
            let [from, to] = [from, to].map(str::to_owned);
            WordpressUpdateInput { from, to }.validate().is_ok()
        };
        assert!(wordpress("7.0", "7.0.1"));
        assert!(wordpress("7.1-RC2", "7.1"));
        for to in ["", "nightly", "trunk", "7.1 --force", "7.1/../x"] {
            assert!(!wordpress("7.0", to), "{to}");
        }
    }
}
