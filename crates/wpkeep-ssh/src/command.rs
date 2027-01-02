//! Builds the text that a server's shell receives. Nothing else may.

use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

/// A folder that no account has. WP-CLI looks for its settings and extensions
/// in the home folder, and root's must not apply to a site.
const NO_HOME: &str = "HOME=/nonexistent";

/// Runs its arguments as a command, and stops them when the input ends, which
/// happens when WPKeep closes the channel and when the connection breaks.
/// The stop signal of SSH isn't enough: OpenSSH ignores it for root.
///
/// A server gives every command its own process group, so `kill 0` reaches
/// the command and everything it started, and nothing else.
const WATCH: &str = r#"exec 3<&0
"$@" </dev/null 3<&- &
command=$!
(read -r _ <&3; kill 0) >/dev/null 2>&1 &
watcher=$!
exec 3<&-
wait "$command"
code=$?
kill "$watcher" 2>/dev/null
exit "$code""#;

/// Runs its arguments as a command that finishes even if the connection breaks,
/// because half a change is worse than a whole one. The output is held back
/// until the end: PHP gives up when nobody reads what it prints.
///
/// A command that hangs is stopped in the end. The first argument says when,
/// in steps of five seconds.
const FINISH: &str = r#"(i=0
while [ "$i" -lt "$1" ]; do sleep 5; i=$((i+1)); done
kill 0) </dev/null >/dev/null 2>&1 &
watcher=$!
shift
said=$("$@" 2>&1 </dev/null)
code=$?
kill "$watcher" 2>/dev/null
printf '%s\n' "$said" >&2
exit "$code""#;

/// Four minutes, which is sooner than WPKeep stops waiting for a change.
const USUAL_LIMIT: &str = "48";
/// A quarter of an hour, which is as long as WordPress locks out other updates.
const WORDPRESS_LIMIT: &str = "180";
/// Six hours, for putting back a big database.
const LONG_LIMIT: &str = "4320";

/// Runs its arguments as a command that gets its input from WPKeep. It sees
/// the end of the input when WPKeep has sent everything, and also when the
/// connection breaks.
const RECEIVE: &str = r#"exec "$@""#;

/// Goes to the folder in its first argument, because a site's settings file can
/// load other files from there by name alone.
///
/// WP-CLI runs PHP that a `wp-cli.yml` names, and looks for one in the current
/// folder and every folder above. If there is one, this stays in `/`.
const ENTER: &str = r#"if cd -P -- "$1" 2>/dev/null; then
folder=$(pwd -P)
while :; do
for file in wp-cli.yml wp-cli.local.yml; do
if [ -e "$folder/$file" ] || [ -L "$folder/$file" ]; then cd /; fi
done
[ -n "$folder" ] || break
folder=${folder%/*}
done
fi
shift
"#;

/// Prints its first argument before anything else. See [`Command::marked_line`].
const MARK: &str = r#"printf '%s' "$1"
shift
"#;

/// Puts the website first when the server is busy.
const GENTLY: [&str; 3] = ["nice", "-n", "19"];

/// What happens to a command when WPKeep lets go of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Stops,
    Finishes(&'static str),
    Receives,
}

/// One program with its arguments.
///
/// The program and the options come from WPKeep's source code, which
/// `&'static str` makes sure of. Anything else enters through
/// [`Command::value`], and every word is quoted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    words: Vec<String>,
    folder: Option<String>,
    runs_site_code: bool,
    ending: Ending,
    gently: bool,
    owner: Option<Owner>,
}

impl Command {
    /// A program of the server, such as `stat`.
    pub fn tool(program: &'static str) -> Self {
        Self {
            words: vec![program.to_owned()],
            folder: None,
            runs_site_code: false,
            ending: Ending::Stops,
            gently: false,
            owner: None,
        }
    }

    /// A program that loads the code of the site in `folder`. Root may never
    /// run it.
    pub fn site_code(program: &str, folder: &str) -> Result<Self> {
        let mut command = Self::tool("");
        command.words = vec![plain(program)?.to_owned()];
        command.folder = Some(plain(folder)?.to_owned());
        command.runs_site_code = true;
        Ok(command)
    }

    pub fn option(mut self, option: &'static str) -> Self {
        self.words.push(option.to_owned());
        self
    }

    /// Adds one argument that ends in a value from outside, such as
    /// `--path=` with a folder.
    pub fn value(mut self, option: &'static str, value: &str) -> Result<Self> {
        self.words.push(format!("{option}{}", plain(value)?));
        Ok(self)
    }

    /// For a command that changes the site. See `FINISH`. Everything it prints
    /// arrives as error text.
    pub fn finishes(mut self) -> Self {
        self.ending = Ending::Finishes(USUAL_LIMIT);
        self
    }

    /// Like [`Self::finishes`], for an update of WordPress itself.
    pub fn finishes_wordpress(mut self) -> Self {
        self.ending = Ending::Finishes(WORDPRESS_LIMIT);
        self
    }

    /// Like [`Self::finishes`], for a change that can take hours.
    pub fn finishes_late(mut self) -> Self {
        self.ending = Ending::Finishes(LONG_LIMIT);
        self
    }

    /// For [`SshConnection::send`](crate::SshConnection::send).
    pub fn receives(mut self) -> Self {
        self.ending = Ending::Receives;
        self
    }

    /// For long work, which the website must not notice.
    pub fn gently(mut self) -> Self {
        self.gently = true;
        self
    }

    /// Runs as the site's owner instead of the account that logged in.
    pub fn owned_by(mut self, owner: Option<Owner>) -> Self {
        self.owner = owner;
        self
    }

    /// Whether root's rights would reach the site's code.
    pub fn is_unsafe_for_root(&self) -> bool {
        self.runs_site_code && self.owner.is_none()
    }

    /// The text for the shell. It starts in `/`. See `ENTER` for site code.
    pub fn line(&self) -> String {
        self.line_with(None)
    }

    /// Like [`Self::line`], and prints `marker` just before the output begins.
    pub fn marked_line(&self, marker: &str) -> String {
        self.line_with(Some(marker))
    }

    fn line_with(&self, marker: Option<&str>) -> String {
        let mut words = Vec::new();
        words.extend(marker);
        words.extend(self.folder.as_deref());
        let script = match self.ending {
            Ending::Stops => WATCH,
            Ending::Finishes(limit) => {
                words.push(limit);
                FINISH
            }
            Ending::Receives => RECEIVE,
        };
        if let Some(Owner(name)) = &self.owner {
            words.extend(["runuser", "-u", name, "--", "env", NO_HOME]);
        }
        if self.gently {
            words.extend(GENTLY);
        }
        words.extend(self.words.iter().map(String::as_str));
        let quoted: Vec<_> = words.into_iter().map(quote).collect();
        let mark = if marker.is_some() { MARK } else { "" };
        let enter = if self.folder.is_some() { ENTER } else { "" };
        format!(
            "cd / && exec sh -c {} wpkeep {}",
            quote(&format!("{mark}{enter}{script}")),
            quoted.join(" ")
        )
    }
}

/// The account that a site's files belong to. Never root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner(String);

impl Owner {
    pub fn new(name: &str) -> Option<Self> {
        let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        // `stat` prints UNKNOWN for an account without a name.
        let refused = name.is_empty()
            || name.starts_with('-')
            || matches!(name, "root" | "UNKNOWN")
            || !name.chars().all(usual);
        (!refused).then(|| Self(name.to_owned()))
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

/// Between single quotes, a POSIX shell gives no character a meaning. Only
/// the quote itself needs care.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn plain(value: &str) -> Result<&str> {
    if value.is_empty() || value.chars().any(char::is_control) {
        Err(WpKeepError::harmless(
            ErrorCode::InvalidInput,
            "This value contains characters that can't be used.",
        ))
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const HOSTILE: &[&str] = &[
        "'; touch /tmp/x; '",
        "$(id)",
        "`id`",
        "\"$HOME\"",
        "a b\\",
        "\\'",
        "''",
        "*",
        "~root",
        "a && b | c > d &",
        "!!",
        "-rf",
        "#",
        "é 日本",
    ];

    #[test]
    fn a_command_is_quoted_word_by_word() {
        let command = Command::site_code("/opt/my wp", "/srv/it's")
            .unwrap()
            .value("--path=", "/srv/it's")
            .unwrap()
            .option("--skip-plugins");
        assert!(command.line().starts_with("cd / && exec sh -c '"));
        assert!(command.line().ends_with(
            r" wpkeep '/srv/it'\''s' '/opt/my wp' '--path=/srv/it'\''s' '--skip-plugins'"
        ));
        assert!(command.is_unsafe_for_root());

        let command = command.owned_by(Owner::new("site-1"));
        assert!(!command.is_unsafe_for_root());
        assert!(command.line().contains(
            r" wpkeep '/srv/it'\''s' 'runuser' '-u' 'site-1' '--' 'env' 'HOME=/nonexistent' '/opt/my wp' "
        ));
    }

    #[test]
    fn a_value_cannot_end_the_line() {
        for bad in ["", "a\nid", "a\0b", "a\rb", "\u{1b}[0m", "\u{85}"] {
            assert!(Command::tool("x").value("", bad).is_err(), "{bad:?}");
            assert!(Command::site_code(bad, "/a").is_err(), "{bad:?}");
            assert!(Command::site_code("a", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_owner_is_a_plain_name_and_never_root() {
        assert!(Owner::new("www-data").is_some());
        for bad in ["", "root", "UNKNOWN", "-c", "a b", "a;id", "a\n"] {
            assert_eq!(Owner::new(bad), None, "{bad:?}");
        }
    }

    /// Starts a line the way a server does: in its own process group, with
    /// an input that stays open.
    #[cfg(unix)]
    fn start(shell: &str, line: &str) -> std::process::Child {
        use std::{os::unix::process::CommandExt, process::Stdio};
        std::process::Command::new(shell)
            .args(["-c", line])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }

    #[cfg(unix)]
    fn finish(mut child: std::process::Child) -> (String, Option<i32>) {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut text).unwrap();
        (text, child.wait().unwrap().code())
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_code_comes_through() {
        let command = Command::tool("sh").option("-c").option("echo hi; exit 7");
        assert_eq!(
            finish(start("sh", &command.line())),
            ("hi\n".to_owned(), Some(7))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_marker_comes_right_before_the_output() {
        let command = Command::site_code("printf", "/")
            .unwrap()
            .option("%s")
            .option("out")
            .gently();
        assert_eq!(
            finish(start("sh", &command.marked_line("it's:"))),
            ("it's:out".to_owned(), Some(0))
        );
    }

    #[cfg(unix)]
    #[test]
    fn site_code_starts_in_its_folder_unless_wp_cli_would_run_a_file_there() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let site = base.join("it's a $(site)");
        std::fs::create_dir(&site).unwrap();
        let start_folder = || {
            let command = Command::site_code("pwd", site.to_str().unwrap()).unwrap();
            let results = ["sh", "bash"].map(|shell| finish(start(shell, &command.line())).0);
            assert_eq!(results[0], results[1]);
            results[0].trim_end().to_owned()
        };
        assert_eq!(start_folder(), site.to_str().unwrap());

        for file in [
            site.join("wp-cli.yml"),
            site.join("wp-cli.local.yml"),
            base.join("wp-cli.yml"),
        ] {
            std::fs::write(&file, "").unwrap();
            assert_eq!(start_folder(), "/", "{}", file.display());
            std::fs::remove_file(&file).unwrap();
            // A link to a file that appears later counts too.
            std::os::unix::fs::symlink("/nonexistent", &file).unwrap();
            assert_eq!(start_folder(), "/", "{}", file.display());
            std::fs::remove_file(&file).unwrap();
        }

        std::fs::remove_dir(&site).unwrap();
        assert_eq!(start_folder(), "/");
    }

    /// Reading to the end only works once every process has let go of the
    /// output, so this also covers what the command started itself.
    #[cfg(unix)]
    #[test]
    fn a_command_and_its_children_stop_when_the_input_ends() {
        let command = Command::tool("sh")
            .option("-c")
            .option("sleep 60 & sleep 60; echo late");
        let mut child = start("sh", &command.line());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(child.try_wait().unwrap(), None, "it must be running");
        let begin = std::time::Instant::now();
        drop(child.stdin.take());
        assert_eq!(finish(child).0, "");
        assert!(begin.elapsed() < std::time::Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn a_change_finishes_although_nobody_listens() {
        let folder = tempfile::tempdir().unwrap();
        let done = folder.path().join("done");
        let command = |script| {
            Command::tool("sh")
                .option("-c")
                .option(script)
                .option("sh")
                .value("", done.to_str().unwrap())
                .unwrap()
                .finishes()
        };
        let mut child = start(
            "sh",
            &command("sleep 1; echo said; echo more; echo x > \"$1\"").line(),
        );
        drop(child.stdin.take());
        drop(child.stdout.take());
        assert!(!done.exists());
        assert!(child.wait().unwrap().success());
        assert!(done.exists());

        let result = finish(start("sh", &command("echo said; exit 7").line()));
        assert_eq!(result, (String::new(), Some(7)));
    }

    /// Asks real shells what they make of it.
    #[cfg(unix)]
    #[test]
    fn hostile_values_reach_a_program_unchanged() {
        for shell in ["sh", "bash"] {
            for value in HOSTILE {
                let command = Command::tool("printf")
                    .option("%s")
                    .value("path=", value)
                    .unwrap();
                assert_eq!(
                    finish(start(shell, &command.line())),
                    (format!("path={value}"), Some(0))
                );
            }
        }
    }
}
