//! Puts a site back from a backup. First everything is sent into folders of
//! its own, which changes nothing on the site and can be cancelled. Then one
//! script on the server swaps the old for the new. It needs no connection to
//! finish, and undoes everything if a step fails.

use std::{collections::BTreeSet, time::Duration};

use tokio::time::Instant;
use wpkeep_core::{
    contracts::{
        BackupPart, BackupSource, Effect, ErrorCode, Progress, Result, RunContext, RunId,
        WpKeepError,
    },
    operations::{BackupScope, RESTORE_BEGINS, SiteRestoreInput, SiteRestoreOutput},
};

use crate::{
    SshConnection,
    backup::{Folders, Root, last_number, path_inside, roots},
    command::Command,
    run::Output,
    wordpress::Site,
};

/// The folders of a restore, which no backup copies.
pub(crate) const RESTORE_FOLDERS: &str = ".wpkeep-restore-*";
const PUT_BACK: &str = include_str!("restore.sh");
/// Longer than the script itself may take.
const PUT_BACK_LIMIT: Duration = Duration::from_secs(6 * 60 * 60 + 300);
const TIDY_LIMIT: Duration = Duration::from_secs(600);
/// So that the site can go on writing while it is restored.
const LEAVE_FREE: u64 = 256 * 1024 * 1024;

/// Makes the restore's own folder in each of the others, and removes what
/// earlier restores left behind before they began. Nobody else may look in.
pub(crate) const PREPARE: &str = r#"umask 077
name=$1
shift
for folder; do
  for old in "$folder"/.wpkeep-restore-*; do
    [ ! -d "$old" ] || [ -e "$old/begun" ] || rm -rf -- "$old"
  done
  own=$folder/.wpkeep-restore-$name
  mkdir "$own" "$own/new" && echo "Require all denied" >"$own/.htaccess" || exit 1
done"#;
const SAVE: &str = r#"umask 077
cat >"$1""#;
/// Removes from what was sent what stays on the site as it is.
const LEAVE_OUT: &str = r#"cd -- "$1" || exit 1
shift
for path; do
  find . -path "./$path" -prune -exec rm -rf -- {} + || exit 1
done"#;
const TIDY: &str = r#"name=$1
shift
for folder; do rm -rf -- "$folder/.wpkeep-restore-$name"; done"#;

struct Plan {
    name: String,
    roots: Vec<Root>,
    /// Has the folder with the database.
    home: String,
}

impl Plan {
    fn new(wanted: &SiteRestoreInput, folders: &Folders) -> Result<Self> {
        let mut roots = roots(&wanted.copied, folders)?;
        if wanted.copied.scope == BackupScope::Database {
            roots.clear();
        }
        let is_nested = |root: &Root| {
            roots
                .iter()
                .any(|other| path_inside(&root.path, &other.path).is_some())
        };
        if roots.iter().any(is_nested) {
            return Err(moved());
        }
        let stay: Vec<_> = roots
            .iter()
            .map(|root| stays(root, &roots, folders))
            .collect();
        for (root, stays) in roots.iter_mut().zip(stay) {
            root.leave_out = stays;
        }
        Ok(Self {
            name: RunId::random().to_string(),
            home: roots
                .first()
                .map_or_else(|| folders.content.clone(), |root| root.path.clone()),
            roots,
        })
    }

    fn folders(&self) -> BTreeSet<&str> {
        let roots = self.roots.iter().map(|root| root.path.as_str());
        roots.chain([self.home.as_str()]).collect()
    }

    fn own(&self, folder: &str) -> String {
        format!("{folder}/.wpkeep-restore-{}", self.name)
    }
}

/// What a restore of `root` leaves as it is: what the backup left out, folders
/// that are links and come on their own, and the settings of the site. The
/// password of the database may be another one by now.
fn stays(root: &Root, roots: &[Root], folders: &Folders) -> Vec<String> {
    let mut stays = root.leave_out.clone();
    let is_whole = root.name.is_empty();
    if is_whole {
        stays.push("wp-config.php".to_owned());
    }
    // The site can have another name for its `wp-content`.
    let content = path_inside(&folders.content, &root.path).unwrap_or("wp-content");
    for other in roots {
        let place = match other.name.split_once('/') {
            _ if other == root => continue,
            Some((_, part)) if is_whole => format!("{content}/{part}"),
            Some((_, part)) if root.name == "wp-content" => part.to_owned(),
            None if is_whole => content.to_owned(),
            _ => continue,
        };
        stays.push(place);
    }
    stays
}

impl Site {
    pub async fn restore(
        &self,
        wanted: &SiteRestoreInput,
        source: &dyn BackupSource,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<SiteRestoreOutput> {
        context.step("Looking at the site.");
        if self.is_multisite(connection, context).await? {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This is a network of several sites. WPKeep can't restore those yet.",
            ));
        }
        let plan = Plan::new(wanted, &self.folders(connection, context).await?)?;
        self.check_room(&plan, wanted.bytes, connection, context)
            .await?;

        let sent = self.send(&plan, wanted, source, connection, context).await;
        let ready = sent.and_then(|()| {
            // Whoever hears this can't cancel any more. If they did just now,
            // it still counts.
            context.step(RESTORE_BEGINS);
            if context.cancel.is_cancelled() {
                Err(WpKeepError::harmless(
                    ErrorCode::Cancelled,
                    "This was cancelled.",
                ))
            } else {
                Ok(())
            }
        });
        if let Err(error) = ready {
            self.tidy(&plan, connection, context).await;
            return Err(error);
        }

        let last = RunContext {
            cancel: Default::default(),
            deadline: Instant::now() + PUT_BACK_LIMIT,
            ..context.clone()
        };
        let output = connection
            .run(&self.put_back(&plan)?, &last)
            .await
            .map_err(|mut error| {
                error.effect = Effect::Unknown;
                error
            })?;
        let result = outcome(&output, &plan.own(&plan.home));
        if matches!(output.exit_code, Some(20 | 21)) {
            self.tidy(&plan, connection, context).await;
        }
        result
    }

    /// Fails if the server has too little space, or if a part of the site is
    /// on a disk of its own and so can't be moved.
    async fn check_room(
        &self,
        plan: &Plan,
        bytes: u64,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<()> {
        let mounts = Command::tool("cat").option("/proc/self/mounts");
        let mounts = connection.run(&mounts, context).await?;
        if plan
            .roots
            .iter()
            .any(|root| has_a_disk_inside(&mounts.stdout, &root.path))
        {
            return Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "A folder of this site is on a disk of its own. WPKeep can't restore such a site yet.",
            ));
        }
        let size = self.wp(&["db", "size", "--size_format=b"])?;
        let size = connection.run(&size, context).await?;
        let database = last_number(&size.stdout).unwrap_or(0);
        let needed = bytes.saturating_add(database).saturating_add(LEAVE_FREE);
        for folder in plan.folders() {
            let command = Command::tool("df")
                .option("-Pk")
                .option("--")
                .value("", folder)?
                .owned_by(self.owner.clone());
            let output = connection.run(&command, context).await?;
            if free_space(&output.stdout).is_some_and(|free| free < needed) {
                return Err(no_room());
            }
        }
        Ok(())
    }

    async fn send(
        &self,
        plan: &Plan,
        wanted: &SiteRestoreInput,
        source: &dyn BackupSource,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<()> {
        let mut prepare = self.shell(PREPARE).value("", &plan.name)?;
        for folder in plan.folders() {
            prepare = prepare.value("", folder)?;
        }
        done(&connection.run(&prepare, context).await?)?;

        let mut missing: BTreeSet<_> = plan.roots.iter().map(|root| root.name.as_str()).collect();
        let mut has_database = false;
        let mut done_bytes = 0;
        while let Some(part) = context.limit(Effect::None, source.next()).await? {
            let command = match &part {
                BackupPart::Database => {
                    has_database = true;
                    let file = format!("{}/new.sql", plan.own(&plan.home));
                    self.shell(SAVE).value("", &file)?
                }
                BackupPart::Files { folder } => {
                    let root = plan.roots.iter().find(|root| root.name == *folder);
                    let root = root.filter(|_| missing.remove(folder.as_str()));
                    let root = root.ok_or_else(moved)?;
                    self.unpack(&format!("{}/new", plan.own(&root.path)))?
                }
            };
            let command = command.receives();
            let tell = |size| {
                done_bytes += size as u64;
                context.report(Progress {
                    phase: "Sending the backup.".to_owned(),
                    done: Some(done_bytes),
                    total: Some(wanted.bytes),
                });
            };
            let sending = connection.send(&command, source, tell);
            done(&context.limit(Effect::None, sending).await?)?;
        }
        if !has_database || !missing.is_empty() {
            return Err(moved());
        }

        for root in &plan.roots {
            let mut command = self
                .shell(LEAVE_OUT)
                .value("", &format!("{}/new", plan.own(&root.path)))?;
            for path in &root.leave_out {
                command = command.value("", path)?;
            }
            done(&connection.run(&command, context).await?)?;
        }
        Ok(())
    }

    fn put_back(&self, plan: &Plan) -> Result<Command> {
        let mut command = Command::site_code("sh", &self.folder)?
            .option("-c")
            .option(PUT_BACK)
            .option("sh")
            .value("", &self.wp_cli)?
            .value("", &self.folder)?
            .value("", &plan.name)?
            .value("", &plan.home)?;
        for root in &plan.roots {
            command = command.value("", &root.path)?;
            for path in &root.leave_out {
                command = command.value("", path)?;
            }
        }
        Ok(command.owned_by(self.owner.clone()).finishes_late())
    }

    /// Removes what was sent. If the connection is gone, the next restore does.
    async fn tidy(&self, plan: &Plan, connection: &SshConnection, context: &RunContext) {
        self.tidy_up(&plan.name, plan.folders(), connection, context)
            .await;
    }

    pub(crate) async fn tidy_up(
        &self,
        name: &str,
        folders: BTreeSet<&str>,
        connection: &SshConnection,
        context: &RunContext,
    ) {
        let tidy = async {
            let mut command = self.shell(TIDY).value("", name)?;
            for folder in folders {
                command = command.value("", folder)?;
            }
            let context = RunContext {
                cancel: Default::default(),
                deadline: Instant::now() + TIDY_LIMIT,
                ..context.clone()
            };
            connection.run(&command, &context).await
        };
        let is_tidy = tidy.await.is_ok_and(|output| output.exit_code == Some(0));
        if !is_tidy {
            tracing::warn!("what was sent for a restore is still on the server");
        }
    }

    /// Unpacks an archive into `folder`.
    pub(crate) fn unpack(&self, folder: &str) -> Result<Command> {
        Ok(Command::tool("env")
            .option("LC_ALL=C")
            .option("tar")
            .option("-x")
            .option("--same-permissions")
            .option("-f")
            .option("-")
            .option("-C")
            .value("", folder)?
            .owned_by(self.owner.clone()))
    }

    pub(crate) fn shell(&self, script: &'static str) -> Command {
        Command::tool("sh")
            .option("-c")
            .option(script)
            .option("sh")
            .owned_by(self.owner.clone())
    }
}

/// Before the site changes, any failure is harmless.
pub(crate) fn done(output: &Output) -> Result<()> {
    if output.exit_code == Some(0) {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let says = |part: &str| text.contains(part);
    Err(if says("No space left") || says("quota exceeded") {
        no_room()
    } else if says("Permission denied") {
        WpKeepError::harmless(
            ErrorCode::PermissionDenied,
            "This account may not write to the site's folders. Nothing was changed.",
        )
    } else {
        WpKeepError::harmless(
            ErrorCode::FilesystemError,
            "The server couldn't save what WPKeep sent. Nothing was changed.",
        )
    })
}

/// What the exit codes of `restore.sh` mean.
fn outcome(output: &Output, home: &str) -> Result<SiteRestoreOutput> {
    let harmless = |code, message: &str| Err(WpKeepError::harmless(code, message));
    match output.exit_code {
        Some(0) => Ok(SiteRestoreOutput {}),
        Some(21) => harmless(
            ErrorCode::FilesystemError,
            "WPKeep couldn't switch on the maintenance page. Another update may be running, or this account may not write to the site's folder. Nothing was changed.",
        ),
        Some(20) => harmless(
            ErrorCode::FilesystemError,
            "The server couldn't begin the restore. Nothing was changed.",
        ),
        Some(22) => harmless(
            ErrorCode::WordpressError,
            "WPKeep couldn't set the site's present database aside, so it changed nothing.",
        ),
        Some(23) => harmless(
            ErrorCode::WordpressError,
            "The server didn't accept the database from the backup. WPKeep put the database from before back.",
        ),
        Some(24) => harmless(
            ErrorCode::FilesystemError,
            "Some of the files couldn't be replaced. WPKeep put the site back as it was before.",
        ),
        Some(30 | 31) => Err(WpKeepError::new(
            ErrorCode::PartialFailure,
            Effect::Partial,
            format!(
                "The restore failed, and WPKeep couldn't undo it. The site shows its maintenance page for up to six hours. Its database and files from before are on the server in {home}."
            ),
        )),
        _ => Err(WpKeepError::new(
            ErrorCode::OutcomeUnknown,
            Effect::Unknown,
            "The server stopped the restore.",
        )),
    }
}

fn free_space(output: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(output);
    let kib: u64 = text
        .lines()
        .rev()
        .find(|line| line.contains('%'))?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()?;
    Some(kib.saturating_mul(1024))
}

/// Linux writes a space in a name as `\040`.
fn has_a_disk_inside(mounts: &[u8], folder: &str) -> bool {
    String::from_utf8_lossy(mounts).lines().any(|line| {
        line.split(' ').nth(1).is_some_and(|place| {
            let place = place
                .replace(r"\040", " ")
                .replace(r"\011", "\t")
                .replace(r"\012", "\n")
                .replace(r"\134", r"\");
            path_inside(&place, folder).is_some()
        })
    })
}

fn no_room() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::FilesystemError,
        "The server has too little free space. A restore needs room for the backup and the site at the same time. Nothing was changed.",
    )
}

fn moved() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "The site keeps its folders in other places than when this backup was made. Save the backup as a ZIP file and restore it by hand.",
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wpkeep_core::{contracts::BackupId, operations::SiteBackupInput};

    use super::*;

    fn plan(scope: BackupScope, content: &str, uploads: &str) -> Result<Plan> {
        let folders = serde_json::from_value(json!({
            "wpkeep_root": "/s",
            "content": content,
            "parts": {
                "plugins": format!("{content}/plugins"),
                "themes": format!("{content}/themes"),
                "mu-plugins": false,
                "uploads": uploads,
            }
        }))
        .unwrap();
        let wanted = SiteRestoreInput {
            backup: BackupId::random(),
            copied: SiteBackupInput {
                scope,
                leave_out: vec!["cache".to_owned()],
                leave_out_tables: Vec::new(),
            },
            bytes: 0,
        };
        Plan::new(&wanted, &folders)
    }

    fn stays(plan: &Plan) -> Vec<(&str, Vec<&str>)> {
        plan.roots
            .iter()
            .map(|root| {
                let stays = root.leave_out.iter().map(String::as_str).collect();
                (root.path.as_str(), stays)
            })
            .collect()
    }

    #[test]
    fn what_the_backup_left_out_stays() {
        let usual = plan(
            BackupScope::Content,
            "/s/wp-content",
            "/s/wp-content/uploads",
        )
        .unwrap();
        assert_eq!(stays(&usual), [("/s/wp-content", vec!["cache"])]);
        let database = plan(BackupScope::Database, "/s/wp-content", "/up").unwrap();
        assert!(database.roots.is_empty());
        assert_eq!(database.home, "/s/wp-content");
        let whole = plan(BackupScope::Everything, "/s/wp-content", "/up").unwrap();
        assert_eq!(whole.home, "/s");
        assert_eq!(
            stays(&whole),
            [
                (
                    "/s",
                    vec!["wp-content/cache", "wp-config.php", "wp-content/uploads"]
                ),
                ("/up", vec![]),
            ]
        );
        // Its `wp-content` is somewhere else, or has another name.
        let apart = plan(BackupScope::Everything, "/c", "/up").unwrap();
        assert_eq!(
            stays(&apart),
            [
                (
                    "/s",
                    vec!["wp-config.php", "wp-content", "wp-content/uploads"]
                ),
                ("/c", vec!["cache", "uploads"]),
                ("/up", vec![]),
            ]
        );
        let named = plan(BackupScope::Everything, "/s/app", "/up").unwrap();
        assert_eq!(
            stays(&named)[0].1,
            ["app/cache", "wp-config.php", "app/uploads"]
        );
        // The uploads hold the rest of the site.
        assert!(plan(BackupScope::Content, "/s/wp-content", "/s").is_err());
    }

    #[test]
    fn the_server_says_how_much_room_there_is_and_where_disks_are() {
        let df = b"WELCOME 100% [x] 1 2 3 4\nFilesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 40 60 40% /a b\n";
        assert_eq!(free_space(df), Some(60 * 1024));
        assert_eq!(free_space(b"df: failed\n"), None);
        let mounts = b"/dev/a / ext4 rw 0 0\n/dev/b /s\\040x/wp-content/uploads ext4 rw 0 0\n";
        assert!(has_a_disk_inside(mounts, "/s x"));
        assert!(!has_a_disk_inside(mounts, "/s"));
        assert!(!has_a_disk_inside(mounts, "/s x/wp-content/uploads"));
    }

    #[test]
    fn only_what_could_not_be_undone_counts_as_a_change() {
        let effect = |code| {
            let output = Output {
                exit_code: code,
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
            outcome(&output, "/s").err().map(|error| error.effect)
        };
        assert_eq!(effect(Some(0)), None);
        for code in 20..=24 {
            assert_eq!(effect(Some(code)), Some(Effect::None), "{code}");
        }
        assert_eq!(effect(Some(30)), Some(Effect::Partial));
        assert_eq!(effect(Some(31)), Some(Effect::Partial));
        assert_eq!(effect(None), Some(Effect::Unknown));
        assert_eq!(effect(Some(1)), Some(Effect::Unknown));
    }

    /// Runs the script itself, with a pretend WP-CLI whose database is a file.
    #[cfg(unix)]
    mod script {
        use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

        use super::super::PUT_BACK;

        const WP: &str = r#"#!/bin/sh
site=${1#--path=}
shift 4
case "$1 $2" in
  "db export") { cat "$site/../db"; echo "-- Dump completed"; } >"$3" ;;
  "db import")
    [ -e "$site/.maintenance" ] || exit 9
    new=$(cat)
    echo "$new" >"$site/../db"
    case $new in *BAD*) exit 1 ;; esac ;;
esac
"#;

        fn write(path: &Path, text: &str) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// The names and contents of everything in a folder.
        fn list(folder: &Path) -> Vec<String> {
            let mut found = Vec::new();
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    found.extend(list(&path));
                } else {
                    let text = fs::read_to_string(&path).unwrap();
                    found.push(format!("{} {text}", path.display()));
                }
            }
            found.sort();
            found
        }

        struct Try {
            base: tempfile::TempDir,
        }

        impl Try {
            fn new(database: &str) -> Self {
                let base = tempfile::tempdir().unwrap();
                let at = |path: &str| base.path().join(path);
                write(&at("wp"), WP);
                fs::set_permissions(at("wp"), fs::Permissions::from_mode(0o700)).unwrap();
                write(&at("db"), "now\n");
                for (path, text) in [
                    ("it's/a b.php", "now"),
                    ("it's/.hidden", "now"),
                    ("it's/added.php", "now"),
                    ("it's/wp-config.php", "now"),
                    ("it's/wp-content/cache/page", "now"),
                    ("it's/wp-content/deep/a/skip.log", "now"),
                    ("up/photo", "now"),
                    ("it's/.wpkeep-restore-x/new/a b.php", "then"),
                    ("it's/.wpkeep-restore-x/new/.hidden", "then"),
                    ("it's/.wpkeep-restore-x/new/wp-content/deep/kept", "then"),
                    ("it's/.wpkeep-restore-x/new.sql", database),
                    ("up/.wpkeep-restore-x/new/photo", "then"),
                ] {
                    write(&at(path), text);
                }
                Self { base }
            }

            fn run(&self) -> Option<i32> {
                let at = |path: &str| self.base.path().join(path);
                let output = Command::new("sh")
                    .args(["-c", PUT_BACK, "sh"])
                    .args([at("wp"), at("it's"), "x".into(), at("it's"), at("it's")])
                    .args(["wp-content/cache", "wp-content/*.log", "wp-config.php"])
                    .args([at("up"), "none".into()])
                    .output()
                    .unwrap();
                output.status.code()
            }

            fn list(&self) -> Vec<String> {
                list(self.base.path())
            }
        }

        #[test]
        fn the_site_is_swapped_as_a_whole() {
            let site = Try::new("then");
            assert_eq!(site.run(), Some(0));
            let base = site.base.path().display();
            let mut expected = vec![
                format!("{base}/db then\n"),
                format!("{base}/it's/.hidden then"),
                format!("{base}/it's/a b.php then"),
                format!("{base}/it's/wp-config.php now"),
                format!("{base}/it's/wp-content/cache/page now"),
                format!("{base}/it's/wp-content/deep/a/skip.log now"),
                format!("{base}/it's/wp-content/deep/kept then"),
                format!("{base}/up/photo then"),
                format!("{base}/wp {WP}"),
            ];
            expected.sort();
            assert_eq!(site.list(), expected);
        }

        fn without_the_restore(site: &Try) -> Vec<String> {
            let mut list = site.list();
            list.retain(|line| !line.contains("wpkeep-restore"));
            for line in &mut list {
                // The pretend export adds its last line.
                *line = line.replace("\n-- Dump completed\n", "\n");
            }
            list
        }

        #[test]
        fn a_database_that_is_refused_changes_nothing() {
            let site = Try::new("BAD");
            let before = without_the_restore(&site);
            assert_eq!(site.run(), Some(23));
            assert_eq!(without_the_restore(&site), before);
            assert!(!site.base.path().join("it's/.wpkeep-restore-x").exists());
        }

        #[test]
        fn a_failure_in_the_last_folder_undoes_the_first() {
            let site = Try::new("then");
            let before = without_the_restore(&site);
            // Its old files have nowhere to go.
            write(&site.base.path().join("up/.wpkeep-restore-x/old"), "");
            assert_eq!(site.run(), Some(24));
            assert_eq!(without_the_restore(&site), before);
        }

        #[test]
        fn another_update_comes_first() {
            let site = Try::new("then");
            let page = site.base.path().join("it's/.maintenance");
            write(&page, "theirs");
            let before = without_the_restore(&site);
            assert_eq!(site.run(), Some(21));
            assert_eq!(without_the_restore(&site), before);

            // One that broke off long ago doesn't count.
            let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
            fs::File::options()
                .write(true)
                .open(&page)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
            assert_eq!(site.run(), Some(0));
            assert!(!page.exists());
        }
    }
}
