//! Copies a site. Nothing is written on the server: the database and the files
//! go straight into the connection.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;
use wpkeep_core::{
    contracts::{
        BackupPart, BackupSink, Effect, ErrorCode, Progress, Result, RunContext, WpKeepError,
    },
    operations::{BackupScope, SiteBackupInput, SiteBackupOutput},
};

use crate::{
    SshConnection,
    changes::Kind,
    command::Command,
    restore::RESTORE_FOLDERS,
    run::{Output, Stream, find},
    wordpress::{Site, failure, find_json},
};

/// For everything before the copy itself.
const LOOK_LIMIT: Duration = Duration::from_secs(300);
const CONTENT: &str = "wp-content";
/// Asks WordPress where its folders really are, because any of them can be a
/// link to somewhere else.
const FOLDERS: &str = r#"echo json_encode(["wpkeep_root" => realpath(ABSPATH), "content" => realpath(WP_CONTENT_DIR), "parts" => ["plugins" => realpath(WP_PLUGIN_DIR), "themes" => realpath(get_theme_root()), "mu-plugins" => realpath(WPMU_PLUGIN_DIR), "uploads" => realpath(wp_get_upload_dir()["basedir"])]]);"#;

const TABLES: &str = r#"global $wpdb; echo json_encode($wpdb->get_col("SHOW TABLES"));"#;

/// How the programs that write a dump begin it. Newer ones start with a
/// setting that keeps a dump from running commands.
const DUMP_STARTS: [&[u8]; 4] = [
    b"-- MySQL dump",
    b"-- MariaDB dump",
    b"/*M!999999\\- enable the sandbox mode",
    b"/*!999999\\- enable the sandbox mode",
];
/// The last line of a dump. Without it, some of the data is missing. A line
/// break inside a value is written as `\n`, so no value can contain this.
const DUMP_END: &[u8] = b"\n-- Dump completed";
/// How much a site may print before the dump.
const MOST_NOISE: usize = 64 * 1024;
/// How much is held back to look for the end.
const DUMP_TAIL: usize = 4 * 1024;

#[derive(Debug, Deserialize)]
pub(crate) struct Folders {
    wpkeep_root: String,
    pub content: String,
    parts: Parts,
}

impl Folders {
    /// Where the plugins or the themes are.
    pub fn of(&self, kind: Kind) -> Option<&str> {
        let folder = match kind {
            Kind::Plugin => &self.parts.plugins,
            Kind::Theme => &self.parts.themes,
        };
        folder.as_str().filter(|path| path.starts_with('/'))
    }
}

/// `false` for a folder that doesn't exist.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Parts {
    plugins: Value,
    themes: Value,
    mu_plugins: Value,
    uploads: Value,
}

/// One folder to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Root {
    /// Where it belongs in the site.
    pub name: String,
    /// Where it is on the server.
    pub path: String,
    /// Paths inside it.
    pub leave_out: Vec<String>,
}

impl Site {
    pub async fn back_up(
        &self,
        wanted: &SiteBackupInput,
        sink: &dyn BackupSink,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<SiteBackupOutput> {
        context.step("Looking at what there is to copy.");
        let look = RunContext {
            deadline: context.deadline.min(Instant::now() + LOOK_LIMIT),
            ..context.clone()
        };
        let roots = if wanted.scope == BackupScope::Database {
            Vec::new()
        } else {
            let folders = self.folders(connection, &look).await?;
            roots(wanted, &folders)?
        };
        let without = self
            .tables(&wanted.leave_out_tables, connection, &look)
            .await?;
        let total = self.size(&roots, connection, &look).await?;
        context.limit(Effect::None, sink.expect(total)).await?;

        let mut copy = Copy {
            sink,
            context,
            done: 0,
            total,
        };
        context
            .limit(Effect::None, async {
                self.copy_database(&without, &mut copy, connection).await?;
                let mut changed_files = 0;
                for root in &roots {
                    changed_files += self.copy_folder(root, &mut copy, connection).await?;
                }
                Ok(SiteBackupOutput { changed_files })
            })
            .await
    }

    pub(crate) async fn folders(
        &self,
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Folders> {
        let command = self.wp(&["eval", FOLDERS])?;
        let output = connection.run(&command, context).await?;
        if output.exit_code != Some(0) {
            return Err(failure(&output));
        }
        find_json(&output.stdout).pop().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidResponse,
                "WordPress didn't say where its files are.",
            )
        })
    }

    /// The tables that match what the user leaves out.
    async fn tables(
        &self,
        leave_out: &[String],
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Vec<String>> {
        if leave_out.is_empty() {
            return Ok(Vec::new());
        }
        let command = self.wp(&["eval", TABLES])?;
        let output = connection.run(&command, context).await?;
        if output.exit_code != Some(0) {
            return Err(failure(&output));
        }
        let tables: Vec<String> = find_json(&output.stdout).pop().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidResponse,
                "WordPress didn't say which tables it has.",
            )
        })?;
        let is_left_out = |table: &&String| {
            // A comma would make it the name of another table.
            !table.contains(',') && leave_out.iter().any(|pattern| matches(pattern, table))
        };
        let without: Vec<_> = tables.iter().filter(is_left_out).cloned().collect();
        if without.len() == tables.len() {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "The backup settings leave out every table of the database.",
            ));
        }
        Ok(without)
    }

    /// About how many bytes will come. Nothing if the server can't tell.
    async fn size(
        &self,
        roots: &[Root],
        connection: &SshConnection,
        context: &RunContext,
    ) -> Result<Option<u64>> {
        let output = connection
            .run(&self.wp(&["db", "size", "--size_format=b"])?, context)
            .await?;
        let Some(mut total) = last_number(&output.stdout) else {
            return Ok(None);
        };
        for root in roots {
            let mut command = Command::tool("du").option("-sk");
            for path in &root.leave_out {
                command = command.value("--exclude=", &format!("{}/{path}", root.path))?;
            }
            let command = command
                .option("--")
                .value("", &root.path)?
                .owned_by(self.owner.clone())
                .gently();
            let output = connection.run(&command, context).await?;
            let Some(size) = folder_size(&output.stdout, &root.path) else {
                return Ok(None);
            };
            total = total.saturating_add(size);
        }
        Ok(Some(total))
    }

    async fn copy_database(
        &self,
        without: &[String],
        copy: &mut Copy<'_>,
        connection: &SshConnection,
    ) -> Result<()> {
        // One view of the data for the whole dump, without locking a table.
        let mut command = self.wp(&[
            "db",
            "export",
            "-",
            "--single-transaction",
            "--quick",
            "--hex-blob",
        ])?;
        if !without.is_empty() {
            command = command.value("--exclude_tables=", &without.join(","))?;
        }
        let command = command.gently();
        copy.sink.begin(BackupPart::Database).await?;
        let mut stream = connection.stream(&command).await?;
        let mut dump = Dump::default();
        while let Some(data) = stream.next().await? {
            // The reason for a failure comes later, so noise is no error yet.
            if let Some(data) = dump.take(&data) {
                copy.write(data, "Copying the database.").await?;
            }
            if dump.is_no_dump() {
                break;
            }
        }
        if !dump.is_no_dump() {
            let output = stream.finish()?;
            if output.exit_code != Some(0) {
                return Err(failure(&output));
            }
        }
        let rest = dump.finish().ok_or_else(|| {
            WpKeepError::harmless(
                ErrorCode::InvalidResponse,
                "The copy of the database is not complete.",
            )
        })?;
        copy.write(rest, "Copying the database.").await?;
        copy.sink.end().await
    }

    /// Answers how many files changed meanwhile.
    async fn copy_folder(
        &self,
        root: &Root,
        copy: &mut Copy<'_>,
        connection: &SshConnection,
    ) -> Result<u32> {
        let mut command = Command::tool("env")
            .option("LC_ALL=C")
            .option("tar")
            .option("-c")
            .option("-f")
            .option("-");
        command = command.value("--exclude=./", RESTORE_FOLDERS)?;
        for path in &root.leave_out {
            command = command.value("--exclude=./", path)?;
        }
        // As the owner, because the site itself named this folder.
        let command = command
            .option("-C")
            .value("", &root.path)?
            .option(".")
            .owned_by(self.owner.clone())
            .gently();
        let folder = root.name.clone();
        copy.sink.begin(BackupPart::Files { folder }).await?;
        let mut stream: Stream<'_> = connection.stream(&command).await?;
        while let Some(data) = stream.next().await? {
            copy.write(data, "Copying the files.").await?;
        }
        let changed = changed_files(&stream.finish()?)?;
        copy.sink.end().await?;
        Ok(changed)
    }
}

struct Copy<'a> {
    sink: &'a dyn BackupSink,
    context: &'a RunContext,
    done: u64,
    total: Option<u64>,
}

impl Copy<'_> {
    async fn write(&mut self, data: Vec<u8>, phase: &str) -> Result<()> {
        self.done += data.len() as u64;
        self.sink.write(data).await?;
        self.context.report(Progress {
            phase: phase.to_owned(),
            done: Some(self.done),
            total: self.total,
        });
        Ok(())
    }
}

/// Which folders hold what the user wants. A folder that is a link to another
/// place comes on its own, because an archive only stores the link.
pub(crate) fn roots(wanted: &SiteBackupInput, folders: &Folders) -> Result<Vec<Root>> {
    let Folders {
        wpkeep_root,
        content,
        parts,
    } = folders;
    if [wpkeep_root, content]
        .iter()
        .any(|path| !path.starts_with('/') || path.len() < 2)
    {
        return Err(WpKeepError::harmless(
            ErrorCode::InvalidResponse,
            "WordPress didn't say where its files are.",
        ));
    }
    let content_root = || Root {
        name: CONTENT.to_owned(),
        path: content.clone(),
        leave_out: wanted.leave_out.clone(),
    };
    let mut roots = Vec::new();
    if wanted.scope == BackupScope::Everything {
        let inside = path_inside(content, wpkeep_root);
        roots.push(Root {
            name: String::new(),
            path: wpkeep_root.clone(),
            leave_out: inside.map_or_else(Vec::new, |inside| {
                let full = |path: &String| format!("{inside}/{path}");
                wanted.leave_out.iter().map(full).collect()
            }),
        });
        if inside.is_none() {
            roots.push(content_root());
        }
    } else {
        roots.push(content_root());
    }
    for (name, path) in [
        ("plugins", &parts.plugins),
        ("themes", &parts.themes),
        ("mu-plugins", &parts.mu_plugins),
        ("uploads", &parts.uploads),
    ] {
        let Some(path) = path.as_str().filter(|path| path.starts_with('/')) else {
            continue;
        };
        let is_covered = |root: &Root| path == root.path || path_inside(path, &root.path).is_some();
        if roots.iter().any(is_covered) {
            continue;
        }
        let here = format!("{name}/");
        roots.push(Root {
            name: format!("{CONTENT}/{name}"),
            path: path.to_owned(),
            leave_out: wanted
                .leave_out
                .iter()
                .filter_map(|path| path.strip_prefix(&here).map(str::to_owned))
                .collect(),
        });
    }
    Ok(roots)
}

pub(crate) fn path_inside<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    path.strip_prefix(folder)?.strip_prefix('/')
}

/// `tar` finishes and says so when files change under it, which is normal on a
/// site that is in use. Any other complaint means that something is missing.
fn changed_files(output: &Output) -> Result<u32> {
    let text = String::from_utf8_lossy(&output.stderr);
    match output.exit_code {
        Some(0) => Ok(0),
        Some(1) => {
            let changed = |line: &&str| {
                line.ends_with("file changed as we read it")
                    || line.contains("File removed before we read it")
                    || line.contains("File shrank by")
            };
            // The text may have been cut in its last line.
            let whole = text.rsplit_once('\n').map_or("", |(whole, _)| whole);
            let notes = whole.lines().filter(|line| line.contains("tar: ./"));
            if notes.clone().next().is_some() && notes.clone().all(|line| changed(&line)) {
                Ok(u32::try_from(notes.count()).unwrap_or(u32::MAX))
            } else {
                Err(unreadable_files(&text))
            }
        }
        Some(126 | 127) => Err(WpKeepError::harmless(
            ErrorCode::Unsupported,
            "This server has no tar program, which WPKeep needs for a backup.",
        )),
        _ => Err(unreadable_files(&text)),
    }
}

fn unreadable_files(text: &str) -> WpKeepError {
    if text.contains("Permission denied") {
        WpKeepError::harmless(
            ErrorCode::PermissionDenied,
            "This account can't read all of the site's files, so the backup would not be complete.",
        )
    } else {
        WpKeepError::harmless(
            ErrorCode::FilesystemError,
            "The server couldn't read all of the site's files, so the backup would not be complete.",
        )
    }
}

/// Whether the name fits a pattern in which `*` stands for any text.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((start, rest)) => name.strip_prefix(start).is_some_and(|name| {
            name.char_indices()
                .map(|(at, _)| &name[at..])
                .chain([""])
                .any(|name| matches(rest, name))
        }),
    }
}

pub(crate) fn last_number(output: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(output);
    text.lines().rev().find_map(|line| line.trim().parse().ok())
}

fn folder_size(output: &[u8], path: &str) -> Option<u64> {
    let text = String::from_utf8_lossy(output);
    let kib: u64 = text
        .lines()
        .find_map(|line| line.strip_suffix(path)?.trim().parse().ok())?;
    Some(kib.saturating_mul(1024))
}

/// Cuts a dump out of what else the site printed.
#[derive(Default)]
struct Dump {
    began: bool,
    held: Vec<u8>,
}

impl Dump {
    /// Answers what is certainly part of the dump.
    fn take(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.held.extend_from_slice(data);
        if !self.began {
            let start = DUMP_STARTS
                .iter()
                .filter_map(|start| find(&self.held, start))
                .min()?;
            self.held.drain(..start);
            self.began = true;
        }
        let ready = self.held.len().checked_sub(DUMP_TAIL).filter(|&n| n > 0)?;
        let rest = self.held.split_off(ready);
        Some(std::mem::replace(&mut self.held, rest))
    }

    fn is_no_dump(&self) -> bool {
        !self.began && self.held.len() > MOST_NOISE
    }

    /// Answers the rest up to the last line, or nothing if that is missing.
    fn finish(mut self) -> Option<Vec<u8>> {
        if !self.began {
            return None;
        }
        let mut last = None;
        let mut from = 0;
        while let Some(at) = find(&self.held[from..], DUMP_END) {
            last = Some(from + at);
            from += at + DUMP_END.len();
        }
        let last = last?;
        let line = last + 1;
        let line = find(&self.held[line..], b"\n").map_or(self.held.len(), |end| line + end);
        self.held.truncate(line);
        self.held.push(b'\n');
        Some(self.held)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn folders(root: &str, content: &str, uploads: Value) -> Folders {
        serde_json::from_value(json!({
            "wpkeep_root": root,
            "content": content,
            "parts": {
                "plugins": format!("{content}/plugins"),
                "themes": format!("{content}/themes"),
                "mu-plugins": false,
                "uploads": uploads,
            }
        }))
        .unwrap()
    }

    fn found(scope: BackupScope, folders: &Folders) -> Vec<(String, String, Vec<String>)> {
        let leave_out = vec!["cache".to_owned(), "uploads/cache".to_owned()];
        roots(
            &SiteBackupInput {
                scope,
                leave_out,
                leave_out_tables: Vec::new(),
            },
            folders,
        )
        .unwrap()
        .into_iter()
        .map(|root| (root.name, root.path, root.leave_out))
        .collect()
    }

    fn root(name: &str, path: &str, leave_out: &[&str]) -> (String, String, Vec<String>) {
        let leave_out = leave_out.iter().map(|&s| s.to_owned()).collect();
        (name.to_owned(), path.to_owned(), leave_out)
    }

    #[test]
    fn every_folder_is_copied_once() {
        let usual = folders("/s", "/s/wp-content", json!("/s/wp-content/uploads"));
        assert_eq!(
            found(BackupScope::Content, &usual),
            [root(
                "wp-content",
                "/s/wp-content",
                &["cache", "uploads/cache"]
            )]
        );
        assert_eq!(
            found(BackupScope::Everything, &usual),
            [root(
                "",
                "/s",
                &["wp-content/cache", "wp-content/uploads/cache"]
            )]
        );
    }

    #[test]
    fn a_star_stands_for_any_text() {
        for (pattern, name) in [
            ("wp_logs", "wp_logs"),
            ("*_logs", "wp_logs"),
            ("wp_*", "wp_"),
            ("*a*a", "banana"),
            ("*", ""),
        ] {
            assert!(matches(pattern, name), "{pattern} {name}");
        }
        for (pattern, name) in [("logs", "wp_logs"), ("*_logs", "wp_logs2"), ("*a*b", "ba")] {
            assert!(!matches(pattern, name), "{pattern} {name}");
        }
    }

    #[test]
    fn a_folder_behind_a_link_comes_on_its_own() {
        let linked = folders("/s", "/s/wp-content", json!("/shared/uploads"));
        let uploads = root("wp-content/uploads", "/shared/uploads", &["cache"]);
        for scope in [BackupScope::Content, BackupScope::Everything] {
            let mut roots = found(scope, &linked);
            assert_eq!((roots.len(), roots.pop().as_ref()), (2, Some(&uploads)));
        }

        // A name that only begins alike is another folder.
        let beside = folders("/s", "/s-content", json!(false));
        assert_eq!(
            found(BackupScope::Everything, &beside),
            [
                root("", "/s", &[]),
                root("wp-content", "/s-content", &["cache", "uploads/cache"])
            ]
        );
        for bad in ["", "/", "relative"] {
            let folders = folders(bad, "/s/wp-content", json!(false));
            assert!(roots(&SiteBackupInput::usual(BackupScope::Content), &folders).is_err());
        }
    }

    fn dump(pieces: &[&[u8]]) -> Option<Vec<u8>> {
        let mut dump = Dump::default();
        let mut all = Vec::new();
        for piece in pieces {
            all.extend(dump.take(piece).unwrap_or_default());
        }
        all.extend(dump.finish()?);
        Some(all)
    }

    #[test]
    fn a_dump_is_cut_out_of_what_a_site_prints() {
        let rows = "INSERT INTO a VALUES ('-- Dump completed');\n".repeat(500);
        let sql = format!("-- MariaDB dump 10\n{rows}-- Dump completed on 2026-12-30\n");
        let noisy = format!("Hello <b>-- My</b>{sql}goodbye");
        for size in [1, 7, 4096, 100_000] {
            let pieces: Vec<_> = noisy.as_bytes().chunks(size).collect();
            assert_eq!(dump(&pieces).unwrap(), sql.as_bytes(), "{size}");
        }
        let short: &[u8] = b"-- MySQL dump 8\n-- Dump completed";
        assert_eq!(dump(&[short]).unwrap(), [short, b"\n"].concat());
    }

    #[test]
    fn a_dump_that_stops_early_is_not_complete() {
        assert_eq!(dump(&[b"-- MySQL dump 8\nCREATE TABLE a"]), None);
        assert_eq!(dump(&[b"Error establishing a database connection"]), None);
        assert_eq!(dump(&[]), None);
    }

    #[test]
    fn only_files_that_changed_are_no_failure() {
        let output = |exit_code, stderr: &str| Output {
            exit_code: Some(exit_code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        };
        let changed = "tar: ./a b.log: file changed as we read it\n";
        let gone = "tar: ./x: File removed before we read it\n";
        assert_eq!(
            changed_files(&output(0, "tar: ./s: socket ignored\n")),
            Ok(0)
        );
        assert_eq!(
            changed_files(&output(1, &format!("{changed}{gone}"))),
            Ok(2)
        );
        for (code, text, expected) in [
            (
                1,
                format!("{changed}tar: ./y: something new\n"),
                ErrorCode::FilesystemError,
            ),
            (1, String::new(), ErrorCode::FilesystemError),
            (
                2,
                "tar: ./y: Cannot open: Permission denied\n".to_owned(),
                ErrorCode::PermissionDenied,
            ),
            (127, String::new(), ErrorCode::Unsupported),
        ] {
            let error = changed_files(&output(code, &text)).unwrap_err();
            assert_eq!(error.code, expected, "{text}");
        }
    }

    #[test]
    fn sizes_are_found_between_other_lines() {
        assert_eq!(last_number(b"WELCOME 7\n1234567\n"), Some(1_234_567));
        assert_eq!(last_number(b"none"), None);
        assert_eq!(folder_size(b"WELCOME\n12\t/a b\n", "/a b"), Some(12 * 1024));
        assert_eq!(folder_size(b"du: failed\n", "/a b"), None);
    }
}
