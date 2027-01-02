//! Reads a WordPress site through WP-CLI.

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use wpkeep_core::{
    contracts::{
        DiagnosticKey, ErrorCode, IdentityStrength, InstallationIdentity, Result, RunContext,
        WpKeepError,
    },
    operations::{
        PhpSource, Plugin, PluginsListOutput, SystemInfoOutput, Theme, ThemeState,
        ThemesListOutput, WordpressReleases, is_small_release,
    },
};

use crate::{
    SshConnection, SshSettings,
    command::{Command, Owner},
    run::Output,
};

/// Each start of WordPress looks for overdue tasks, as a visit does. It would
/// run them or leave its lock set, when WPKeep only wants to read.
pub const NO_CRON: &str = r#"--exec=WP_CLI::add_wp_hook("muplugins_loaded", function () { remove_action("init", "wp_cron"); });"#;

/// Older versions were not tested.
const OLDEST_WP_CLI: (u32, u32) = (2, 10);
const LONGEST_NAME: usize = 255;
/// In bytes. Twice the longest output.
const MOST_EFFORT: usize = 8 * 1024 * 1024;
/// How much of a failed command's normal output is searched, in bytes.
const MOST_SEARCHED: usize = 64 * 1024;
/// What starting an attempt costs, compared with reading a byte.
const ATTEMPT: usize = 64;

/// Follows `WP_Automatic_Updater` and `Core_Upgrader::should_update_to_version`.
const UPDATES_ITSELF: &str = r#"
$is = function ($name) { return defined($name) && constant($name); };
$all = get_site_option('auto_update_core_major', 'unset') === 'enabled';
$small = get_site_option('auto_update_core_minor', 'enabled') === 'enabled';
if (defined('WP_AUTO_UPDATE_CORE')) {
    $chosen = constant('WP_AUTO_UPDATE_CORE');
    $all = $chosen === true || in_array($chosen, ['beta', 'rc', 'development', 'branch-development'], true);
    $small = $all || $chosen === 'minor';
}
if ($is('AUTOMATIC_UPDATER_DISABLED') || $is('DISALLOW_FILE_MODS')) {
    $all = $small = false;
}
echo json_encode(['wordpress_updates_itself' => $all ? 'all' : ($small ? 'small' : 'none')]);
"#;

/// A WordPress folder that was found on the server, and how to run WP-CLI for
/// it.
pub struct Site {
    pub(crate) folder: String,
    pub(crate) wp_cli: String,
    pub(crate) owner: Option<Owner>,
    /// The first two numbers.
    pub wp_cli_version: (u32, u32),
}

#[derive(Deserialize)]
struct CliInfo {
    php_version: String,
    wp_cli_version: String,
}

#[derive(Deserialize)]
struct ConfigValue {
    name: String,
    value: String,
}

#[derive(Deserialize)]
struct PluginRow {
    file: String,
    name: String,
    title: String,
    version: String,
    status: String,
    /// `available`, or another word. WP-CLI 3 says `false` for a must-use
    /// plugin.
    update: Value,
    update_version: Option<String>,
}

#[derive(Deserialize)]
struct ThemeRow {
    name: String,
    title: String,
    version: String,
    status: String,
    /// `available`, or another word. WP-CLI 3 says `false` for a must-use
    /// plugin.
    update: Value,
    update_version: Option<String>,
}

/// What WordPress noted when it last looked for a newer version of itself.
#[derive(Deserialize)]
struct CoreUpdates {
    updates: Vec<CoreUpdate>,
    /// The version that was installed at the time.
    version_checked: String,
}

#[derive(Deserialize)]
struct CoreUpdate {
    /// `upgrade`, or a word such as `latest` or `autoupdate`.
    response: String,
    current: String,
}

impl Site {
    /// Looks for the folder, decides which account to use, and checks that
    /// WP-CLI is there and new enough.
    pub async fn find(
        connection: &SshConnection,
        settings: &SshSettings,
        context: &RunContext,
    ) -> Result<Self> {
        context.step(format!(
            "Looking for WordPress in {}.",
            settings.site_folder
        ));
        let mut site = Self {
            wp_cli_version: (0, 0),
            folder: settings.site_folder.clone(),
            wp_cli: settings.wp_cli.clone(),
            owner: connection
                .owner_to_use(&settings.site_folder, context)
                .await?,
        };
        context.step(match &site.owner {
            Some(owner) => format!(
                "Starting WP-CLI as {}, who owns the site's files.",
                owner.name()
            ),
            None => "Starting WP-CLI.".to_owned(),
        });
        let info = site.cli_info(connection, context).await?;
        if let (Some(cli), Some(php)) = (
            find_version(info.wp_cli_version.as_bytes()),
            find_version(info.php_version.as_bytes()),
        ) {
            context.step(format!("WP-CLI {cli} runs with PHP {php}."));
        }
        if is_too_old(&info.wp_cli_version) {
            let (major, minor) = OLDEST_WP_CLI;
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                format!("WP-CLI on this server is too old. WPKeep needs {major}.{minor} or newer."),
            ));
        }
        site.wp_cli_version = numbers(&info.wp_cli_version).unwrap_or_default();
        Ok(site)
    }

    pub async fn identify(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<InstallationIdentity> {
        context.step("Starting WordPress to ask for its address.");
        let home = self.wp(&["option", "get", "home", "--format=json"])?;
        let database = self.wp(&[
            "config",
            "list",
            "DB_HOST",
            "DB_NAME",
            "table_prefix",
            "--strict",
            "--format=json",
        ])?;
        let (home, database) = tokio::join!(
            succeed(connection, &home, context),
            succeed(connection, &database, context)
        );
        let home_url = find_address(&home?.stdout).ok_or_else(unreadable)?;
        let database_hash = match database {
            Ok(output) => database_hash(&output.stdout),
            Err(error) if error.code.is_transient() || error.code == ErrorCode::Cancelled => {
                return Err(error);
            }
            // Some hosts keep these values elsewhere. The address still counts.
            Err(error) => {
                tracing::info!(code = ?error.code, "the database settings can't be read");
                context.step("The database settings can't be read, so only the address identifies this site.");
                None
            }
        };
        Ok(InstallationIdentity {
            home_url,
            database_hash,
            agent_id: None,
            strength: IdentityStrength::Verified,
        })
    }

    pub async fn system_info(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<SystemInfoOutput> {
        let (version, updates, info, multisite, updates_itself) = tokio::try_join!(
            self.wordpress_version(connection, context),
            self.core_updates(connection, context),
            self.cli_info(connection, context),
            self.is_multisite(connection, context),
            self.updates_itself(connection, context),
        )?;
        Ok(SystemInfoOutput {
            wordpress_update: core_update(&updates, &version),
            wordpress_small_update: small_core_update(&updates, &version),
            wordpress_updates_itself: updates_itself,
            wordpress_version: version,
            php_version: info.php_version,
            php_source: PhpSource::CommandLine,
            multisite,
        })
    }

    pub async fn plugins(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<PluginsListOutput> {
        let fields = "--fields=file,name,title,version,status,update,update_version";
        let rows = self.list("plugin", fields, connection, context).await?;
        Ok(PluginsListOutput {
            plugins: rows.into_iter().filter_map(plugin).collect(),
        })
    }

    pub async fn themes(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<ThemesListOutput> {
        let fields = "--fields=name,title,version,status,update,update_version";
        let rows = self.list("theme", fields, connection, context).await?;
        Ok(ThemesListOutput {
            themes: rows.into_iter().map(theme).collect(),
        })
    }

    async fn list<Row: DeserializeOwned>(
        &self,
        what: &'static str,
        fields: &'static str,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Vec<Row>> {
        // Without the update check, this is a pure read.
        let list = self.wp(&[what, "list", "--skip-update-check", fields, "--format=json"])?;
        let output = succeed(connection, &list, context).await?;
        // Something else may have printed an empty list.
        find_json::<Vec<Row>>(&output.stdout)
            .into_iter()
            .max_by_key(Vec::len)
            .ok_or_else(unreadable)
    }

    /// Reads it from a file, so it works even if WordPress doesn't start.
    pub async fn wordpress_version(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<String> {
        let output = succeed(connection, &self.wp(&["core", "version"])?, context).await?;
        find_version(&output.stdout).ok_or_else(unreadable)
    }

    /// Runs a script as the site's owner, from the same folder as WP-CLI. It
    /// gets the program and the site's folder first.
    pub fn script(&self, script: &'static str) -> Result<Command> {
        Ok(Command::site_code("sh", &self.folder)?
            .option("-c")
            .option(script)
            .option("sh")
            .value("", &self.wp_cli)?
            .value("--path=", &self.folder)?
            .owned_by(self.owner.clone()))
    }

    /// Reads WordPress's own note. Asking for updates would change the site.
    async fn core_updates(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Vec<u8>> {
        let words = [
            "transient",
            "get",
            "update_core",
            "--network",
            "--format=json",
        ];
        match succeed(connection, &self.wp(&words)?, context).await {
            Ok(output) => Ok(output.stdout),
            Err(error) if error.code.is_transient() || error.code == ErrorCode::Cancelled => {
                Err(error)
            }
            // The versions still count without it.
            Err(error) => {
                tracing::info!(code = ?error.code, "the note about updates can't be read");
                Ok(Vec::new())
            }
        }
    }

    /// What WordPress would install by itself. A plugin can still change that.
    async fn updates_itself(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Option<WordpressReleases>> {
        #[derive(Deserialize)]
        struct Answer {
            wordpress_updates_itself: WordpressReleases,
        }
        match succeed(connection, &self.wp(&["eval", UPDATES_ITSELF])?, context).await {
            Ok(output) => Ok(find_json::<Answer>(&output.stdout)
                .pop()
                .map(|answer| answer.wordpress_updates_itself)),
            Err(error) if error.code.is_transient() || error.code == ErrorCode::Cancelled => {
                Err(error)
            }
            // The versions still count without it.
            Err(error) => {
                tracing::info!(code = ?error.code, "how WordPress updates itself can't be read");
                Ok(None)
            }
        }
    }

    /// Also shows whether WordPress starts at all.
    pub async fn is_multisite(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<bool> {
        let command = self.wp(&["core", "is-installed", "--network"])?;
        let output = connection.run(&command, context).await?;
        match output.exit_code {
            Some(0) => Ok(true),
            // "No" and "failed" share a code. Only a failure explains itself.
            Some(1) if !has_error(&output.stderr) => Ok(false),
            _ => Err(failure(&output)),
        }
    }

    async fn cli_info(&self, connection: &SshConnection, context: &RunContext) -> Result<CliInfo> {
        let command = self.wp(&["cli", "info", "--format=json"])?;
        let output = connection.run(&command, context).await?;
        if output.exit_code != Some(0) {
            return Err(cli_failure(&output));
        }
        find_json(&output.stdout).pop().ok_or_else(unreadable)
    }

    /// Leaves the site's plugins and themes out, so that they can't get in the
    /// way.
    pub fn wp(&self, words: &[&'static str]) -> Result<Command> {
        let words = [&["--skip-plugins", "--skip-themes"], words].concat();
        self.wp_with_plugins(&words)
    }

    /// Starts WordPress with everything that is switched on, as the website
    /// does.
    pub fn wp_with_plugins(&self, words: &[&'static str]) -> Result<Command> {
        let mut command = Command::site_code(&self.wp_cli, &self.folder)?
            .value("--path=", &self.folder)?
            .option("--skip-packages")
            .option(NO_CRON);
        for word in words {
            command = command.option(word);
        }
        Ok(command.owned_by(self.owner.clone()))
    }
}

pub async fn succeed(
    connection: &SshConnection,
    command: &Command,
    context: &RunContext,
) -> Result<Output> {
    let output = connection.run(command, context).await?;
    if output.exit_code == Some(0) {
        Ok(output)
    } else {
        Err(failure(&output))
    }
}

/// Recognizes the usual failures by their text. The text itself goes nowhere,
/// because a site can write anything into it.
pub fn failure(output: &Output) -> WpKeepError {
    let text = String::from_utf8_lossy(&output.stderr);
    let says = |part: &str| text.contains(part);
    let (code, message) = match output.exit_code {
        Some(126 | 127) => (
            ErrorCode::Unsupported,
            "WP-CLI wasn't found on this server, or it can't start. Install it, or enter where it is.".to_owned(),
        ),
        _ if says("does not seem to be a WordPress installation") => {
            (ErrorCode::InvalidInput, NO_WORDPRESS.to_owned())
        }
        _ if says("wp-config.php") && says("Permission denied") => {
            (ErrorCode::PermissionDenied, NOT_ALLOWED.to_owned())
        }
        _ if says("Error establishing a database connection") => (
            ErrorCode::WordpressError,
            "WordPress can't reach its database.".to_owned(),
        ),
        exit => match why_php_stopped(output) {
            Some(reason) => (
                ErrorCode::WordpressError,
                format!("{CANNOT_START} {reason}"),
            ),
            // PHP ends with 255 after a fatal error.
            None if exit == Some(255) => (
                ErrorCode::WordpressError,
                format!("{CANNOT_START} It gave no reason. The server's PHP error log may have one."),
            ),
            None => (ErrorCode::WpCliFailed, "WP-CLI couldn't do this.".to_owned()),
        },
    };
    let error = WpKeepError::harmless(code, message);
    match output.exit_code {
        Some(exit) => error.with_diagnostic(DiagnosticKey::ExitCode, exit.to_string()),
        None => error,
    }
}

/// This command doesn't start WordPress, so WordPress isn't to blame.
fn cli_failure(output: &Output) -> WpKeepError {
    let mut error = failure(output);
    if error.code == ErrorCode::WordpressError {
        error.code = ErrorCode::Unsupported;
        error.message =
            "WP-CLI can't run with the PHP that this server uses for commands.".to_owned();
    }
    error
}

/// Explains a failed start in WPKeep's own words. Only the name of a function
/// or of one of the site's files is taken from the output, because the rest
/// of an error text can contain passwords.
pub fn why_php_stopped(output: &Output) -> Option<String> {
    // PHP writes to either one, depending on its settings.
    let printed = &output.stdout[..output.stdout.len().min(MOST_SEARCHED)];
    let errors = String::from_utf8_lossy(&output.stderr);
    let printed = String::from_utf8_lossy(printed);
    let lines = || errors.lines().chain(printed.lines());
    let find = |parts: &[&str]| lines().find(|line| parts.iter().any(|part| line.contains(part)));

    if find(&["you have requested is not installed"]).is_some() {
        return Some(
            "Its database has no WordPress tables with the prefix from wp-config.php.".to_owned(),
        );
    }
    if find(&["Your server is running PHP version"]).is_some() {
        return Some(
            "The PHP that this server uses for commands is too old for it. The website may use a newer one.".to_owned(),
        );
    }
    if find(&["missing the MySQL extension"]).is_some() {
        return Some(
            "The PHP that this server uses for commands has no MySQL extension. The website may use another PHP.".to_owned(),
        );
    }
    let (line, reason) = if let Some(line) = find(&["Allowed memory size", "Out of memory"]) {
        (line, "PHP ran out of memory.".to_owned())
    } else if let Some(line) = find(&["Parse error", "syntax error,"]) {
        (
            line,
            "PHP couldn't read one of its files. The PHP that this server uses for commands may be older than the website's.".to_owned(),
        )
    } else if let Some(line) = find(&["Failed opening required"]) {
        (line, "It needs a file that is missing.".to_owned())
    } else if let Some((line, name)) =
        lines().find_map(|line| Some((line, missing_function(line)?)))
    {
        (
            line,
            format!("PHP doesn't know the function {name}(). A PHP extension may be missing."),
        )
    } else {
        let line = find(&["Fatal error", "Uncaught ", "critical error on this website"])?;
        (line, "Its code stopped with an error.".to_owned())
    };
    // WP-CLI can name the file on a later line than the reason.
    let place =
        place(line).or_else(|| lines().filter(|line| line.contains("rror")).find_map(place));
    Some(match place {
        Some(place) => format!("{reason} This happened in {place}."),
        None => reason,
    })
}

fn missing_function(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("Call to undefined function ")?;
    let (name, _) = rest.split_once("()")?;
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '\\');
    (!name.is_empty() && name.len() <= LONGEST_NAME && name.chars().all(usual)).then_some(name)
}

/// The file of the site that PHP names at the end of an error, as in
/// `... in /home/a/wp-content/b.php:3` or `... in /home/a/wp-content/b.php on line 3`.
fn place(line: &str) -> Option<String> {
    let line = line.trim_end();
    let (rest, number) = line
        .rsplit_once(" on line ")
        .or_else(|| line.rsplit_once(':'))?;
    let number: u32 = number.parse().ok()?;
    // WP-CLI runs the settings file as text of its own.
    if rest.ends_with("eval()'d code") {
        return Some("wp-config.php".to_owned());
    }
    let start = [
        "/wp-content/",
        "/wp-includes/",
        "/wp-admin/",
        "/wp-config.php",
    ]
    .iter()
    .filter_map(|folder| rest.rfind(folder))
    .min()?;
    let file = &rest[start + 1..];
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_');
    (file.len() <= LONGEST_NAME && file.ends_with(".php") && file.chars().all(usual))
        .then(|| format!("{file}, line {number}"))
}

pub const NO_WORDPRESS: &str = "There is no WordPress site in this folder.";
pub const NOT_ALLOWED: &str = "This account may not read the site's files.";
const CANNOT_START: &str = "WordPress couldn't start on this site.";

pub fn unreadable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidResponse,
        "The site sent an answer WPKeep doesn't understand.",
    )
}

fn has_error(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .lines()
        .any(|line| line.starts_with("Error:") || line.contains("PHP Fatal error"))
}

/// The address in the answer to `wp option get home --format=json`.
pub fn find_address(output: &[u8]) -> Option<String> {
    find_json::<String>(output)
        .into_iter()
        .rfind(|text| text.starts_with("http://") || text.starts_with("https://"))
}

/// Finds every value of the expected shape in output that may contain
/// anything else as well. Login files and plugins print where they like.
/// WP-CLI writes each answer on one line.
pub fn find_json<T: DeserializeOwned>(output: &[u8]) -> Vec<T> {
    let mut found = Vec::new();
    // Nested nonsense could otherwise be read again from each of its starts.
    let mut effort = MOST_EFFORT;
    for line in output.split(|byte| *byte == b'\n') {
        let mut at = 0;
        while let Some(next) = line[at..]
            .iter()
            .position(|byte| matches!(byte, b'[' | b'{' | b'"'))
        {
            at += next;
            let mut values = serde_json::Deserializer::from_slice(&line[at..]).into_iter::<T>();
            match values.next() {
                Some(Ok(value)) => {
                    found.push(value);
                    at += values.byte_offset();
                }
                Some(Err(error)) => {
                    at += 1;
                    effort = effort.saturating_sub(error.column() + ATTEMPT);
                    if effort == 0 {
                        tracing::info!("gave up searching a site's answer");
                        return found;
                    }
                }
                None => break,
            }
        }
    }
    found
}

/// The last line that is a version and nothing else.
fn find_version(output: &[u8]) -> Option<String> {
    String::from_utf8_lossy(output)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| {
            let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
            numbers(line).is_some() && line.chars().all(usual)
        })
        .map(str::to_owned)
}

/// The first two numbers of a version such as `2.12.0-alpha`.
fn numbers(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split(['.', '-']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn is_too_old(version: &str) -> bool {
    numbers(version).is_none_or(|found| found < OLDEST_WP_CLI)
}

fn database_hash(output: &[u8]) -> Option<String> {
    let values = find_json::<Vec<ConfigValue>>(output)
        .into_iter()
        .max_by_key(Vec::len)?;
    let value = |name: &str| {
        values
            .iter()
            .find(|value| value.name == name)
            .map(|value| value.value.as_str())
    };
    let parts = [value("DB_HOST")?, value("DB_NAME")?, value("table_prefix")?];
    let digest = Sha256::digest(parts.join("\0"));
    Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The newer version that WordPress would offer. A note from before the last
/// update of WordPress is out of date.
fn core_update(output: &[u8], installed: &str) -> Option<String> {
    offers(output, installed)
        .find(|update| update.response == "upgrade")
        .map(|update| update.current)
}

/// WordPress names the newest release first, and the small ones only as what it
/// could install by itself.
fn small_core_update(output: &[u8], installed: &str) -> Option<String> {
    offers(output, installed)
        .filter(|update| matches!(update.response.as_str(), "upgrade" | "autoupdate"))
        .map(|update| update.current)
        .filter(|version| is_small_release(installed, version))
        .max_by_key(|version| all_numbers(version))
}

fn offers(output: &[u8], installed: &str) -> impl Iterator<Item = CoreUpdate> {
    find_json::<CoreUpdates>(output)
        .into_iter()
        .filter(move |note| note.version_checked == installed)
        .flat_map(|note| note.updates)
        .filter(move |update| update.current != installed)
}

fn all_numbers(version: &str) -> Vec<u32> {
    version
        .split(['.', '-'])
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

fn plugin(row: PluginRow) -> Option<Plugin> {
    let active = match row.status.as_str() {
        "active" | "active-network" => true,
        "inactive" => false,
        // Must-use plugins and drop-ins can't be switched or updated.
        _ => return None,
    };
    let title = tidy(&row.title);
    Some(Plugin {
        name: if title.is_empty() { row.name } else { title },
        file: row.file,
        version: tidy(&row.version),
        active,
        update: known_update(&row.update, row.update_version),
    })
}

fn theme(row: ThemeRow) -> Theme {
    let title = tidy(&row.title);
    Theme {
        name: if title.is_empty() {
            row.name.clone()
        } else {
            title
        },
        folder: row.name,
        version: tidy(&row.version),
        state: match row.status.as_str() {
            "active" => ThemeState::Active,
            "parent" => ThemeState::Parent,
            _ => ThemeState::Inactive,
        },
        update: known_update(&row.update, row.update_version),
    }
}

/// A version that needs a newer PHP or WordPress than the site has, or a paid
/// licence, is listed too, but can't be installed.
fn known_update(state: &Value, version: Option<String>) -> Option<String> {
    version
        .filter(|_| state == "available")
        .map(|version| tidy(&version))
        .filter(|version| !version.is_empty())
}

/// One odd plugin must not hide the whole list.
pub fn tidy(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LONGEST_NAME)
        .collect();
    plain.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(exit_code: u32, stderr: &str) -> ErrorCode {
        let error = failure(&Output {
            exit_code: Some(exit_code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        });
        assert!(!error.message.contains("secret"));
        error.code
    }

    #[test]
    fn failures_are_told_apart() {
        use ErrorCode::*;
        for (exit, text, code) in [
            (127, "env: 'wp': No such file or directory", Unsupported),
            (126, "", Unsupported),
            (
                1,
                "Error: This does not seem to be a WordPress installation.\nPass --path",
                InvalidInput,
            ),
            (
                1,
                "PHP Warning:  file_get_contents(/a/wp-config.php): Failed to open stream: Permission denied in x\nError: Strange wp-config.php file",
                PermissionDenied,
            ),
            (
                1,
                "Error: Error establishing a database connection.",
                WordpressError,
            ),
            (255, "PHP Fatal error:  secret", WordpressError),
            (
                1,
                "Error: The site you have requested is not installed.",
                WordpressError,
            ),
            (1, "Error: something new, with a secret", WpCliFailed),
        ] {
            assert_eq!(failed(exit, text), code, "{text}");
        }
    }

    fn explained(exit_code: u32, stdout: &str, stderr: &str) -> String {
        let error = failure(&Output {
            exit_code: Some(exit_code),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        });
        assert_eq!(error.code, ErrorCode::WordpressError, "{stdout}{stderr}");
        assert!(!error.message.contains("secret"), "{}", error.message);
        error
            .message
            .strip_prefix(CANNOT_START)
            .unwrap()
            .trim()
            .to_owned()
    }

    /// The texts come from WP-CLI 2.10 with PHP 7.4 and WP-CLI 3.0 with
    /// PHP 8.3, with secrets added.
    #[test]
    fn a_failed_start_is_explained_without_its_text() {
        let file = "/home/a secret b/wp-content/mu-plugins/a.php";
        for text in [
            format!(
                "PHP Fatal error:  Uncaught Error: Call to undefined function mb_x() in {file}:7\nStack trace:\n#0 /home/wp-settings.php(500): f('secret')"
            ),
            format!(
                "Error: There has been a critical error on this website.\n\nUncaught Error: Call to undefined function mb_x() in {file}:7"
            ),
        ] {
            assert_eq!(
                explained(1, "", &text),
                "PHP doesn't know the function mb_x(). A PHP extension may be missing. This happened in wp-content/mu-plugins/a.php, line 7."
            );
            assert_eq!(explained(255, &text, ""), explained(1, "", &text));
        }

        let memory = "PHP Fatal error:  Allowed memory size of 134217728 bytes exhausted (tried to allocate 20480 bytes) in /a/wp-includes/load.php on line 12";
        assert_eq!(
            explained(255, "", memory),
            "PHP ran out of memory. This happened in wp-includes/load.php, line 12."
        );
        assert!(
            explained(
                1,
                "",
                "mmap() failed: [12] Cannot allocate memory\nOut of memory"
            )
            .ends_with("PHP ran out of memory.")
        );
        let syntax =
            format!("PHP Parse error:  syntax error, unexpected 'secret' in {file} on line 1");
        assert!(explained(255, "", &syntax).ends_with("in wp-content/mu-plugins/a.php, line 1."));
        let missing = format!("Uncaught Error: Failed opening required '/secret.php' in {file}:1");
        assert!(explained(1, "", &missing).starts_with("It needs a file that is missing."));
        let settings = "PHP Fatal error:  Uncaught Error: secret in phar:///usr/local/bin/wp/php/WP_CLI/Runner.php(1334) : eval()'d code:1";
        assert_eq!(
            explained(255, "", settings),
            "Its code stopped with an error. This happened in wp-config.php."
        );
        assert!(
            explained(1, "", "Error: The site you have requested is not installed.\nYour table prefix is 'secret_'.")
                .contains("prefix")
        );
        assert!(
            explained(
                1,
                "Your server is running PHP version 7.4.3 but WordPress 7.0 requires at least 8.0.",
                ""
            )
            .contains("too old")
        );
        assert!(explained(255, "", "").contains("error log"));
    }

    #[test]
    fn hostile_names_are_left_out() {
        for text in [
            "Uncaught Error: Call to undefined function <b>secret</b>() in /a/wp-content/se cret.php:1",
            "Uncaught Error: x in /a/wp-content/\u{202e}secret.php:1",
            "Uncaught Error: x in /a/wp-content/secret:1",
            "Uncaught Error: x in /home/secret.php:1",
        ] {
            assert_eq!(explained(1, "", text), "Its code stopped with an error.");
        }
    }

    #[test]
    fn a_broken_wp_cli_is_not_blamed_on_wordpress() {
        let error = cli_failure(&Output {
            exit_code: Some(255),
            stdout: Vec::new(),
            stderr: b"PHP Fatal error:  secret".to_vec(),
        });
        assert_eq!(error.code, ErrorCode::Unsupported);
        assert!(!error.message.contains("WordPress"));
    }

    #[test]
    fn answers_are_found_between_other_text() {
        let output = br#"WELCOME [to] "the" {server}
Notice: [{"file":1}] <br>[{"file":"a\/a.php","name":"a","title":"[A] \"x\"","version":"1.0","status":"active","update":"none","update_version":""}]
bye []"#;
        let rows = find_json::<Vec<PluginRow>>(output);
        let longest = rows.into_iter().max_by_key(Vec::len).unwrap();
        assert_eq!(longest[0].file, "a/a.php");
        assert_eq!(longest[0].title, "[A] \"x\"");

        assert!(find_json::<CliInfo>(b"nothing here").is_empty());
        assert!(find_json::<Vec<PluginRow>>(br#"[{"file":"a"#).is_empty());
    }

    #[test]
    fn a_newer_wordpress_counts_only_while_the_note_is_current() {
        let note = |response: &str, checked: &str| {
            format!(
                r#"Hello {{"updates":[{{"response":"{response}","current":"7.1","locale":"en_US"}},{{"response":"autoupdate","current":"7.0.2"}}],"last_checked":1,"version_checked":"{checked}"}}"#
            )
        };
        let found = |note: &str| core_update(note.as_bytes(), "7.0");
        assert_eq!(found(&note("upgrade", "7.0")).as_deref(), Some("7.1"));
        assert_eq!(found(&note("latest", "7.0")), None);
        assert_eq!(found(&note("upgrade", "6.9")), None);
        assert_eq!(found("false"), None);
        assert_eq!(found(""), None);

        // A repair is known even if a big release comes first.
        let small = |note: &str, installed| small_core_update(note.as_bytes(), installed);
        let big_first = note("upgrade", "7.0");
        assert_eq!(small(&big_first, "7.0").as_deref(), Some("7.0.2"));
        assert_eq!(small(&note("upgrade", "7.0.2"), "7.0.2"), None);
        assert_eq!(small(&note("upgrade", "7.1"), "7.1"), None);
        let two = r#"{"updates":[{"response":"autoupdate","current":"7.0.9"},{"response":"autoupdate","current":"7.0.10"}],"version_checked":"7.0"}"#;
        assert_eq!(small(two, "7.0").as_deref(), Some("7.0.10"));
    }

    #[test]
    fn searching_hostile_output_stays_quick() {
        let start = std::time::Instant::now();
        for part in ["[", "[{\"file\":", "{\"a\":[", "\"", "[ "] {
            let output = part.repeat(1024 * 1024 / part.len());
            assert!(find_json::<Vec<PluginRow>>(output.as_bytes()).is_empty());
            assert!(find_json::<CliInfo>(output.as_bytes()).is_empty());
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(30));
    }

    #[test]
    fn the_database_is_known_only_by_its_hash() {
        let output = br#"noise [{"name":"table_prefix","value":"wp_"},{"name":"DB_NAME","value":"shop"},{"name":"DB_HOST","value":"localhost"}]"#;
        // printf 'localhost\0shop\0wp_' | sha256sum
        assert_eq!(
            database_hash(output).as_deref(),
            Some("59ffda3d8a49b83a17cacb5eaf26ee28f616d4dd13e75a2d73a0138d7a919ca7")
        );
        assert_eq!(database_hash(br#"[{"name":"DB_NAME","value":"a"}]"#), None);
    }

    #[test]
    fn versions_are_recognized() {
        assert_eq!(
            find_version(b"Welcome to 10.0.0.1!\n7.0\n").as_deref(),
            Some("7.0")
        );
        assert_eq!(
            find_version(b"6.9-beta2-61000\n").as_deref(),
            Some("6.9-beta2-61000")
        );
        assert_eq!(find_version(b"no version"), None);

        assert!(is_too_old("2.9.0"));
        assert!(is_too_old("unknown"));
        assert!(!is_too_old("2.10.0"));
        assert!(!is_too_old("3.0.1"));
        assert!(!is_too_old("2.13-alpha"));
    }

    #[test]
    fn plugins_are_tidied_and_special_ones_left_out() {
        let row = |title: &str, status: &str, update: Option<&str>| PluginRow {
            file: "a/a.php".to_owned(),
            name: "a".to_owned(),
            title: title.to_owned(),
            version: String::new(),
            status: status.to_owned(),
            update: "available".into(),
            update_version: update.map(str::to_owned),
        };
        let found = plugin(row("Two\nlines", "active-network", Some("2.0"))).unwrap();
        assert_eq!(found.name, "Two lines");
        assert!(found.active);
        assert_eq!(found.update.as_deref(), Some("2.0"));

        let found = plugin(row("", "inactive", Some(""))).unwrap();
        assert_eq!((found.name.as_str(), found.active), ("a", false));
        assert_eq!(found.update, None);
        assert!(plugin(row("A", "inactive", None)).unwrap().update.is_none());
        let mut blocked = row("A", "inactive", Some("2.0"));
        blocked.update = "unavailable".into();
        assert_eq!(plugin(blocked).unwrap().update, None);
        assert!(plugin(row("A", "must-use", None)).is_none());
        assert!(plugin(row("A", "dropin", None)).is_none());
    }

    #[test]
    fn a_theme_that_another_builds_on_is_told_apart() {
        let row = |title: &str, status: &str| ThemeRow {
            name: "astra".to_owned(),
            title: title.to_owned(),
            version: "4.8".to_owned(),
            status: status.to_owned(),
            update: "none".into(),
            update_version: None,
        };
        assert_eq!(theme(row("Astra", "active")).state, ThemeState::Active);
        assert_eq!(theme(row("Astra", "parent")).state, ThemeState::Parent);
        let found = theme(row("", "inactive"));
        assert_eq!(
            (found.name.as_str(), found.folder.as_str()),
            ("astra", "astra")
        );
        assert_eq!(found.state, ThemeState::Inactive);
    }
}
