//! Finds WordPress and WP-CLI on a server, so that nobody has to type where
//! they are.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use tokio::sync::OnceCell;
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        AdapterKind, Authentication, ConnectionProfile, ErrorCode, Result, RunContext, WpKeepError,
    },
};

use crate::{SshConnection, SshSettings, command::Command};

const FIND: &str = include_str!("find.sh");
/// What the shell is asked for if the script found nothing. It explains best
/// what is wrong.
const USUAL_WP_CLI: &str = "wp";
/// More would be no help to choose from.
const MOST_SITES: usize = 200;

/// A folder with WordPress in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFolder {
    /// Complete, as the settings of a profile want it.
    pub folder: String,
    pub wordpress_version: Option<String>,
}

/// What `find.sh` printed.
#[derive(Debug, Default, PartialEq, Eq)]
struct Found {
    wp_cli: Option<String>,
    /// Sites of the account that logged in.
    own: Vec<FoundFolder>,
    /// Sites that it can see, but that belong to someone else.
    others: Vec<FoundFolder>,
    /// The search took too long, so there may be more.
    is_cut: bool,
}

/// Where the site and WP-CLI are: what the user entered, or else what the
/// script finds. It runs at most once per connection.
pub struct Place {
    settings: SshSettings,
    found: OnceCell<Found>,
}

impl Place {
    pub fn new(settings: SshSettings) -> Self {
        Self {
            settings,
            found: OnceCell::new(),
        }
    }

    /// Fails if there is no site, or if it takes the user to tell which one.
    pub async fn folder(&self, connection: &SshConnection, context: &RunContext) -> Result<&str> {
        match &self.settings.site_folder {
            Some(folder) => Ok(folder),
            None => self.found(connection, context).await?.only_site(),
        }
    }

    pub async fn wp_cli(&self, connection: &SshConnection, context: &RunContext) -> Result<&str> {
        match &self.settings.wp_cli {
            Some(wp_cli) => Ok(wp_cli),
            None => {
                let found = self.found(connection, context).await?;
                Ok(found.wp_cli.as_deref().unwrap_or(USUAL_WP_CLI))
            }
        }
    }

    /// The site's folder, if the user didn't enter it. WP-CLI is looked up
    /// again each time, because an update of the server can move it.
    pub fn to_save(&self) -> BTreeMap<String, String> {
        let folder = self.found.get().and_then(|found| found.only_site().ok());
        folder
            .filter(|_| self.settings.site_folder.is_none())
            .map(|folder| ("path".to_owned(), folder.to_owned()))
            .into_iter()
            .collect()
    }

    async fn found(&self, connection: &SshConnection, context: &RunContext) -> Result<&Found> {
        self.found
            .get_or_try_init(|| async {
                let with_sites = self.settings.site_folder.is_none();
                let found = look(connection, with_sites, context).await?;
                if self.settings.wp_cli.is_none() {
                    context.step(match &found.wp_cli {
                        Some(wp_cli) => format!("Found WP-CLI at {wp_cli}."),
                        None => "Found no WP-CLI in the usual places.".to_owned(),
                    });
                }
                Ok(found)
            })
            .await
    }
}

impl Found {
    /// Skips every line that the script didn't write.
    fn read(text: &str) -> Self {
        let mut found = Self::default();
        let mut seen = BTreeSet::new();
        for line in text.lines() {
            if line == "wpkeep-cut" {
                found.is_cut = true;
            } else if let Some(path) = line.strip_prefix("wpkeep-wp:") {
                found.wp_cli = is_location(path).then(|| path.to_owned());
            } else if let Some(site) = line.strip_prefix("wpkeep-site:") {
                let mut parts = site.splitn(3, ':');
                let (Some(whose), Some(version), Some(folder)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                if !is_location(folder) || seen.len() == MOST_SITES || !seen.insert(folder) {
                    continue;
                }
                let site = FoundFolder {
                    folder: folder.to_owned(),
                    wordpress_version: (!version.is_empty()).then(|| version.to_owned()),
                };
                if whose == "own" {
                    found.own.push(site);
                } else {
                    found.others.push(site);
                }
            }
        }
        // A site comes before the ones inside it.
        found.own.sort_by(|a, b| a.folder.cmp(&b.folder));
        found.others.sort_by(|a, b| a.folder.cmp(&b.folder));
        found
    }

    /// The account's own site, if it has just one. WP-CLI runs the code of the
    /// site, so someone else's is never used without asking.
    fn only_site(&self) -> Result<&str> {
        let message = match (&self.own[..], &self.others[..]) {
            ([site], _) if !self.is_cut => return Ok(&site.folder),
            ([], []) => {
                "The login works, but WPKeep found no WordPress. Enter the site's folder under Change connection."
            }
            _ => "The login works. Choose the site's folder to finish.",
        };
        Err(WpKeepError::harmless(ErrorCode::InvalidInput, message))
    }
}

/// Logs in and looks for WordPress, so that the user can choose. Finding
/// nothing isn't an error, because the user can name the folder.
pub async fn find_sites(
    profile: &ConnectionProfile,
    authentication: &dyn Authentication,
    host_keys: &Arc<HostKeys>,
    context: &RunContext,
) -> Result<Vec<FoundFolder>> {
    if profile.kind != AdapterKind::SSH {
        return Err(WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "This isn't an SSH connection.",
        ));
    }
    let connection = SshConnection::open(profile, authentication, host_keys, context).await?;
    let found = look(&connection, true, context).await;
    connection.close().await;
    found.map(|found| [found.own, found.others].concat())
}

async fn look(connection: &SshConnection, with_sites: bool, context: &RunContext) -> Result<Found> {
    context.step(if with_sites {
        "Looking for WordPress and WP-CLI on the server."
    } else {
        "Looking for WP-CLI on the server."
    });
    let output = connection.run(&command(with_sites), context).await?;
    // What it finds is checked when it is used, so a failure needs no message
    // of its own.
    if output.exit_code != Some(0) {
        tracing::info!(exit_code = ?output.exit_code, "the search on the server failed");
    }
    Ok(Found::read(&String::from_utf8_lossy(&output.stdout)))
}

fn command(with_sites: bool) -> Command {
    Command::tool("sh")
        .option("-c")
        .option(FIND)
        .option("wpkeep")
        .option(if with_sites { "sites" } else { "wp-cli" })
}

/// A name that isn't UTF-8 can't be sent back to the server as it is.
fn is_location(path: &str) -> bool {
    path.len() > 1
        && path.starts_with('/')
        && !path.contains(|c: char| c.is_control() || c == char::REPLACEMENT_CHARACTER)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn site(folder: &str, version: Option<&str>) -> FoundFolder {
        FoundFolder {
            folder: folder.to_owned(),
            wordpress_version: version.map(str::to_owned),
        }
    }

    #[test]
    fn only_the_lines_of_the_script_count() {
        let found = Found::read(
            "Welcome!\nwpkeep-wp:/usr/local/bin/wp\nwpkeep-site:own:7.0:/home/a/b: c\n\
             wpkeep-site:own:7.0:/home/a/b: c\nwpkeep-site:own::relative\nwpkeep-site:own:/x\n\
             wpkeep-site:other::/srv/x\n/home/else",
        );
        assert_eq!(found.wp_cli.unwrap(), "/usr/local/bin/wp");
        assert_eq!(found.own, [site("/home/a/b: c", Some("7.0"))]);
        assert_eq!(found.others, [site("/srv/x", None)]);
    }

    #[test]
    fn a_site_is_used_without_asking_only_if_there_is_no_doubt() {
        let only = |text: &str| Found::read(text).only_site().map(str::to_owned);
        assert_eq!(only("wpkeep-site:own::/a").unwrap(), "/a");
        let with_others = "wpkeep-site:other::/b\nwpkeep-site:own::/a";
        assert_eq!(only(with_others).unwrap(), "/a");
        for doubtful in [
            "",
            "wpkeep-site:other::/a",
            "wpkeep-site:own::/a\nwpkeep-site:own::/b",
            "wpkeep-site:own::/a\nwpkeep-cut",
        ] {
            let error = only(doubtful).unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidInput, "{doubtful}");
        }
    }

    #[cfg(unix)]
    mod script {
        use std::{
            fs,
            os::unix::{
                fs::{PermissionsExt, symlink},
                process::CommandExt,
            },
            path::Path,
            process::{Command as Process, Stdio},
        };

        use super::*;

        fn run(home: &Path, with_sites: bool, path: &str) -> Found {
            let mut child = Process::new("sh")
                .args(["-c", &command(with_sites).line()])
                .env("HOME", home)
                .env("PATH", path)
                .env("SHELL", "/bin/sh")
                // The command stops its whole group, which must not be the test's.
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let _input = child.stdin.take();
            let output = child.wait_with_output().unwrap();
            let mut found = Found::read(&String::from_utf8(output.stdout).unwrap());
            // The computer that runs the test may have sites of its own.
            let home = home.to_str().unwrap();
            found.own.retain(|site| site.folder.starts_with(home));
            found
        }

        fn write(file: &Path, text: &str) {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn wordpress(folder: &Path) {
            write(&folder.join("wp-load.php"), "<?php");
            write(&folder.join("wp-config.php"), "<?php");
            write(
                &folder.join("wp-includes/version.php"),
                "<?php\n/** $wp_version = 'no' */\n$wp_version = '7.0.1';\n",
            );
        }

        fn program(file: &Path) {
            write(file, "#!/bin/sh\n");
            fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        #[test]
        fn sites_are_found_in_sub_folders() {
            let folder = tempfile::tempdir().unwrap();
            // Some systems keep temporary folders behind a link.
            let base = folder.path().canonicalize().unwrap();
            let home = base.join("home");
            let here = [
                "domains/one.test/public_html",
                "domains/one.test/public_html/blog",
                "it's $(touch injected) a site",
                "webapps/shop",
            ];
            for site in here {
                wordpress(&home.join(site));
            }
            // The settings may be one folder up.
            wordpress(&home.join("bedrock/web/wp"));
            fs::rename(
                home.join("bedrock/web/wp/wp-config.php"),
                home.join("bedrock/web/wp-config.php"),
            )
            .unwrap();
            // None of these is a site to choose.
            wordpress(&home.join(".trash/old"));
            wordpress(&home.join("webapps/shop/wp-content/uploads/copy"));
            wordpress(&home.join("unpacked"));
            fs::remove_file(home.join("unpacked/wp-config.php")).unwrap();
            write(&home.join("lonely/wp-load.php"), "<?php");
            symlink(home.join("webapps"), home.join("link")).unwrap();
            symlink("/", home.join("everything")).unwrap();

            let found = run(&home, true, "/usr/bin:/bin");
            let mut expected: Vec<_> = here.into_iter().chain(["bedrock/web/wp"]).collect();
            expected.sort_unstable();
            let expected: Vec<_> = expected
                .into_iter()
                .map(|name| site(home.join(name).to_str().unwrap(), Some("7.0.1")))
                .collect();
            assert_eq!(found.own, expected);
            assert!(!home.join("injected").exists());
        }

        #[test]
        fn a_link_in_the_home_folder_leads_to_a_site_elsewhere() {
            let folder = tempfile::tempdir().unwrap();
            let base = folder.path().canonicalize().unwrap();
            wordpress(&base.join("elsewhere/site"));
            fs::create_dir(base.join("home")).unwrap();
            symlink(base.join("elsewhere"), base.join("home/www")).unwrap();

            let mut child = Process::new("sh");
            child
                .args(["-c", FIND, "wpkeep", "sites"])
                .env("HOME", base.join("home"));
            let text = String::from_utf8(child.output().unwrap().stdout).unwrap();
            let site = format!(
                "wpkeep-site:own:7.0.1:{}",
                base.join("elsewhere/site").display()
            );
            assert!(text.lines().any(|line| line == site), "{text}");
        }

        #[test]
        fn wp_cli_is_found_like_which_finds_it() {
            let home = tempfile::tempdir().unwrap();
            let wp = home.path().join("tools/wp");
            program(&wp);
            let path = format!("{}:/usr/bin:/bin", wp.parent().unwrap().display());
            let found = run(home.path(), false, &path);
            assert_eq!(found.wp_cli.as_deref(), wp.to_str());
            assert_eq!(found.own, []);
        }

        #[test]
        fn wp_cli_is_found_where_only_a_normal_login_looks() {
            // A computer that has WP-CLI answers before this is tried.
            if Path::new("/usr/local/bin/wp").exists() || Path::new("/usr/bin/wp").exists() {
                return;
            }
            let folder = tempfile::tempdir().unwrap();
            let home = folder.path().canonicalize().unwrap();
            let run = || run(&home, false, "/usr/bin:/bin").wp_cli;
            assert_eq!(run(), None);

            program(&home.join("own tools/wp"));
            write(
                &home.join(".profile"),
                "echo Welcome\nPATH=\"$HOME/own tools:$PATH\"\n",
            );
            assert_eq!(run().as_deref(), home.join("own tools/wp").to_str());

            program(&home.join("bin/wp"));
            assert_eq!(run().as_deref(), home.join("bin/wp").to_str());
        }
    }
}
