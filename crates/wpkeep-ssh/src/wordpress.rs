//! Reads a WordPress site through WP-CLI.

use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use wpkeep_core::{
    contracts::{
        DiagnosticKey, ErrorCode, IdentityStrength, InstallationIdentity, Result, RunContext,
        WpKeepError,
    },
    operations::{PhpSource, Plugin, PluginsListOutput, SystemInfoOutput},
};

use crate::{
    SshConnection, SshSettings,
    command::{Command, Owner},
    run::Output,
};

/// Older versions were not tested.
const OLDEST_WP_CLI: (u32, u32) = (2, 10);
const LONGEST_NAME: usize = 255;
/// In bytes. Twice the longest output.
const MOST_EFFORT: usize = 8 * 1024 * 1024;
/// What starting an attempt costs, compared with reading a byte.
const ATTEMPT: usize = 64;

/// A WordPress folder that was found on the server, and how to run WP-CLI for
/// it.
pub struct Site {
    folder: String,
    wp_cli: String,
    owner: Option<Owner>,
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
    update_version: Option<String>,
}

impl Site {
    /// Looks for the folder, decides which account to use, and checks that
    /// WP-CLI is there and new enough.
    pub async fn find(
        connection: &SshConnection,
        settings: &SshSettings,
        context: &RunContext,
    ) -> Result<Self> {
        let site = Self {
            folder: settings.site_folder.clone(),
            wp_cli: settings.wp_cli.clone(),
            owner: connection
                .owner_to_use(&settings.site_folder, context)
                .await?,
        };
        let info = site.cli_info(connection, context).await?;
        if is_too_old(&info.wp_cli_version) {
            let (major, minor) = OLDEST_WP_CLI;
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                format!("WP-CLI on this server is too old. WPKeep needs {major}.{minor} or newer."),
            ));
        }
        Ok(site)
    }

    pub async fn identify(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<InstallationIdentity> {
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
        let home_url = find_json::<String>(&home?.stdout)
            .into_iter()
            .rfind(|text| text.starts_with("http://") || text.starts_with("https://"))
            .ok_or_else(unreadable)?;
        let database_hash = match database {
            Ok(output) => database_hash(&output.stdout),
            Err(error) if error.code.is_transient() || error.code == ErrorCode::Cancelled => {
                return Err(error);
            }
            // Some hosts keep these values elsewhere. The address still counts.
            Err(error) => {
                tracing::info!(code = ?error.code, "the database settings can't be read");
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
        let version = self.wp(&["core", "version"])?;
        let (version, info, multisite) = tokio::try_join!(
            succeed(connection, &version, context),
            self.cli_info(connection, context),
            self.is_multisite(connection, context),
        )?;
        Ok(SystemInfoOutput {
            wordpress_version: find_version(&version.stdout).ok_or_else(unreadable)?,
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
        // Without the update check, this is a pure read.
        let list = self.wp(&[
            "plugin",
            "list",
            "--skip-update-check",
            "--fields=file,name,title,version,status,update_version",
            "--format=json",
        ])?;
        let output = succeed(connection, &list, context).await?;
        // Something else may have printed an empty list.
        let rows = find_json::<Vec<PluginRow>>(&output.stdout)
            .into_iter()
            .max_by_key(Vec::len)
            .ok_or_else(unreadable)?;
        Ok(PluginsListOutput {
            plugins: rows.into_iter().filter_map(plugin).collect(),
        })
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
        let output = succeed(connection, &command, context).await?;
        find_json(&output.stdout).pop().ok_or_else(unreadable)
    }

    fn wp(&self, words: &[&'static str]) -> Result<Command> {
        let mut command = Command::site_code(&self.wp_cli)?
            .value("--path=", &self.folder)?
            .option("--skip-plugins")
            .option("--skip-themes")
            .option("--skip-packages");
        for word in words {
            command = command.option(word);
        }
        Ok(command.owned_by(self.owner.clone()))
    }
}

async fn succeed(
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
fn failure(output: &Output) -> WpKeepError {
    let text = String::from_utf8_lossy(&output.stderr);
    let says = |part: &str| text.contains(part);
    let (code, message) = match output.exit_code {
        Some(126 | 127) => (
            ErrorCode::Unsupported,
            "WP-CLI wasn't found on this server, or it can't start. Install it, or enter where it is.",
        ),
        _ if says("does not seem to be a WordPress installation") => {
            (ErrorCode::InvalidInput, NO_WORDPRESS)
        }
        _ if says("wp-config.php") && says("Permission denied") => {
            (ErrorCode::PermissionDenied, NOT_ALLOWED)
        }
        // PHP ends with 255 after a fatal error.
        Some(255) => (ErrorCode::WordpressError, CANNOT_START),
        _ if says("Error establishing a database connection") => (
            ErrorCode::WordpressError,
            "WordPress can't reach its database.",
        ),
        _ if says("critical error on this website") || says("is not installed") => {
            (ErrorCode::WordpressError, CANNOT_START)
        }
        _ => (ErrorCode::WpCliFailed, "WP-CLI couldn't do this."),
    };
    let error = WpKeepError::harmless(code, message);
    match output.exit_code {
        Some(exit) => error.with_diagnostic(DiagnosticKey::ExitCode, exit.to_string()),
        None => error,
    }
}

pub const NO_WORDPRESS: &str = "There is no WordPress site in this folder.";
pub const NOT_ALLOWED: &str = "This account may not read the site's files.";
const CANNOT_START: &str = "WordPress couldn't start on this site.";

fn unreadable() -> WpKeepError {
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

/// Finds every value of the expected shape in output that may contain
/// anything else as well. Login files and plugins print where they like.
/// WP-CLI writes each answer on one line.
fn find_json<T: DeserializeOwned>(output: &[u8]) -> Vec<T> {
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
        update: row
            .update_version
            .map(|update| tidy(&update))
            .filter(|update| !update.is_empty()),
    })
}

/// One odd plugin must not hide the whole list.
fn tidy(text: &str) -> String {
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

    #[test]
    fn answers_are_found_between_other_text() {
        let output = br#"WELCOME [to] "the" {server}
Notice: [{"file":1}] <br>[{"file":"a\/a.php","name":"a","title":"[A] \"x\"","version":"1.0","status":"active","update_version":""}]
bye []"#;
        let rows = find_json::<Vec<PluginRow>>(output);
        let longest = rows.into_iter().max_by_key(Vec::len).unwrap();
        assert_eq!(longest[0].file, "a/a.php");
        assert_eq!(longest[0].title, "[A] \"x\"");

        assert!(find_json::<CliInfo>(b"nothing here").is_empty());
        assert!(find_json::<Vec<PluginRow>>(br#"[{"file":"a"#).is_empty());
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
        assert!(plugin(row("A", "must-use", None)).is_none());
        assert!(plugin(row("A", "dropin", None)).is_none());
    }
}
