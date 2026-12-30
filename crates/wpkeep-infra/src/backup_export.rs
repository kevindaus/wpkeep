//! Reads a backup again: to check it, or to turn it into a normal ZIP file.

use std::{
    collections::HashSet,
    fs::File,
    io::{self, ErrorKind, Read, Write},
    path::Path,
};

use tar::{Archive, EntryType};
use time::{OffsetDateTime, PrimitiveDateTime};
use tokio_util::sync::CancellationToken;
use wpkeep_core::contracts::{BackupPart, ErrorCode, Result, WpKeepError};
use zip::{CompressionMethod, ZipWriter, result::ZipError, write::SimpleFileOptions};

use crate::{
    BackupContents, RecoveryCode,
    backup_file::{BackupAbout, BackupReader, OpenError, damaged},
    backup_sink::write_failed,
    database::keep_private,
};

const DATABASE: &str = "database.sql";
const FILES: &str = "files";
const LINKS: &str = "links.txt";

/// Reads the whole file and counts what is in it.
pub async fn check_backup(
    path: &Path,
    code: RecoveryCode,
    cancel: CancellationToken,
) -> Result<BackupContents> {
    let path = path.to_owned();
    blocking(move || {
        let mut found = BackupContents::default();
        let mut has_database = false;
        let stopped = cancel.clone();
        open(&path, &code)?
            .parts(|part, content| {
                let mut content = Stoppable {
                    from: content,
                    cancel: &cancel,
                    bytes: 0,
                };
                match part {
                    BackupPart::Database => {
                        io::copy(&mut content, &mut io::sink())?;
                        has_database |= content.bytes > 0;
                    }
                    BackupPart::Files { .. } => {
                        for entry in Archive::new(&mut content).entries()? {
                            match entry?.header().entry_type() {
                                EntryType::Regular | EntryType::Link => found.files += 1,
                                EntryType::Symlink => found.links += 1,
                                _ => {}
                            }
                        }
                        // The archive ends before the last few empty blocks.
                        io::copy(&mut content, &mut io::sink())?;
                    }
                }
                found.bytes += content.bytes;
                Ok(())
            })
            .map_err(|error| failed(&error, &stopped))?;
        if has_database {
            Ok(found)
        } else {
            Err(failed(&damaged(), &stopped))
        }
    })
    .await
}

/// What a backup file says about itself.
pub async fn about_backup(path: &Path, code: RecoveryCode) -> Result<BackupAbout> {
    let path = path.to_owned();
    blocking(move || Ok(open(&path, &code)?.about)).await
}

/// Writes a ZIP file with the database as SQL and the files in their folders.
/// It isn't encrypted. A file that is there already is replaced only once the
/// new one is complete.
pub async fn save_backup_as_zip(
    backup: &Path,
    code: RecoveryCode,
    target: &Path,
    cancel: CancellationToken,
) -> Result<()> {
    let (backup, target) = (backup.to_owned(), target.to_owned());
    blocking(move || {
        let mut unfinished = target.clone().into_os_string();
        unfinished.push(".unfinished");
        let unfinished = Path::new(&unfinished);
        let reader = open(&backup, &code)?;
        let result = (|| {
            let file = File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(unfinished)
                .map_err(|error| write_failed(&error))?;
            keep_private(unfinished)?;
            write_zip(reader, file, &cancel).map_err(|error| failed(&error, &cancel))?;
            std::fs::rename(unfinished, &target).map_err(|error| write_failed(&error))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(unfinished);
        }
        result
    })
    .await
}

fn write_zip(reader: BackupReader, file: File, cancel: &CancellationToken) -> io::Result<()> {
    let mut zip = ZipWriter::new(file);
    let mut names = HashSet::new();
    let mut links = String::new();
    // A part can be the target of a link in a part before it.
    let mut folders = Vec::new();
    reader.parts(|part, content| {
        let mut content = Stoppable {
            from: content,
            cancel,
            bytes: 0,
        };
        match part {
            BackupPart::Database => {
                zip.start_file(DATABASE, options(None, None))
                    .map_err(zip_failed)?;
                io::copy(&mut content, &mut zip)?;
            }
            BackupPart::Files { folder } => {
                let base = if folder.is_empty() {
                    FILES.to_owned()
                } else {
                    format!("{FILES}/{folder}")
                };
                add_files(&mut zip, &mut content, &base, &mut names, &mut links)?;
                folders.push(base);
            }
        }
        Ok(())
    })?;
    if !links.is_empty() {
        zip.start_file(LINKS, options(None, None))
            .map_err(zip_failed)?;
        zip.write_all(b"These are links to other places on the server. What they lead to is only here if it has a folder of its own.\n\n")?;
        zip.write_all(links.as_bytes())?;
    }
    zip.finish().map_err(zip_failed)?.sync_all()
}

fn add_files(
    zip: &mut ZipWriter<File>,
    content: &mut dyn Read,
    base: &str,
    names: &mut HashSet<String>,
    links: &mut String,
) -> io::Result<()> {
    for entry in Archive::new(content).entries()? {
        let mut entry = entry?;
        let header = entry.header();
        let options = options(header.mode().ok(), header.mtime().ok());
        let kind = header.entry_type();
        let Some(name) = inside(base, &entry.path_bytes())? else {
            continue;
        };
        match kind {
            EntryType::Directory => zip.add_directory(name, options).map_err(zip_failed)?,
            EntryType::Regular if names.insert(name.clone()) => {
                zip.start_file(name, options).map_err(zip_failed)?;
                io::copy(&mut entry, zip)?;
            }
            // The same file under a second name. Its data came with the first.
            EntryType::Link if names.insert(name.clone()) => {
                let first = entry.link_name_bytes().ok_or_else(damaged)?;
                let first = inside(base, &first)?.ok_or_else(damaged)?;
                zip.deep_copy_file(&first, &name).map_err(zip_failed)?;
            }
            // A link in a ZIP file could make a program write elsewhere.
            EntryType::Symlink => {
                let target = entry.link_name_bytes().unwrap_or_default();
                links.push_str(&format!("{name} -> {}\n", String::from_utf8_lossy(&target)));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The name in the ZIP file, or nothing for the folder itself. The site chose
/// these names, and none may lead out of the folder.
fn inside(base: &str, path: &[u8]) -> io::Result<Option<String>> {
    let path = String::from_utf8_lossy(path);
    let parts: Vec<_> = path
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    if path.starts_with('/') || parts.contains(&"..") {
        return Err(damaged());
    }
    Ok((!parts.is_empty()).then(|| format!("{base}/{}", parts.join("/"))))
}

fn options(mode: Option<u32>, changed: Option<u64>) -> SimpleFileOptions {
    let changed = changed
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
        .and_then(|at| zip::DateTime::try_from(PrimitiveDateTime::new(at.date(), at.time())).ok());
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        // Nobody knows the size of the database beforehand.
        .large_file(true)
        .unix_permissions(mode.unwrap_or(0o644) & 0o777);
    match changed {
        Some(changed) => options.last_modified_time(changed),
        None => options,
    }
}

/// Ends with an error once the user cancels.
struct Stoppable<'a> {
    from: &'a mut dyn Read,
    cancel: &'a CancellationToken,
    bytes: u64,
}

impl Read for Stoppable<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let count = self.from.read(into)?;
        self.bytes += count as u64;
        Ok(count)
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(is_damaged()))
}

pub(crate) fn open(path: &Path, code: &RecoveryCode) -> Result<BackupReader> {
    BackupReader::open(path, code).map_err(|error| match error {
        OpenError::NoBackup => {
            WpKeepError::harmless(ErrorCode::InvalidInput, "This file isn't a WPKeep backup.")
        }
        OpenError::OtherKey => WpKeepError::harmless(
            ErrorCode::CredentialNotFound,
            "This backup was made with another recovery code. Enter that code to open it.",
        ),
        OpenError::Read(error) if error.kind() == ErrorKind::NotFound => WpKeepError::harmless(
            ErrorCode::StorageFailed,
            "The backup file is gone. It may have been moved or deleted.",
        ),
        OpenError::Read(error) => failed(&error, &CancellationToken::new()),
    })
}

fn zip_failed(error: ZipError) -> io::Error {
    match error {
        ZipError::Io(error) => error,
        _ => damaged(),
    }
}

pub(crate) fn failed(error: &io::Error, cancel: &CancellationToken) -> WpKeepError {
    if cancel.is_cancelled() {
        return WpKeepError::harmless(ErrorCode::Cancelled, "This was cancelled.");
    }
    match error.kind() {
        // The archive's own errors have no kind.
        ErrorKind::InvalidData | ErrorKind::UnexpectedEof | ErrorKind::Other => is_damaged(),
        ErrorKind::StorageFull => write_failed(error),
        kind => {
            tracing::error!(?kind, "could not read or export a backup file");
            WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "WPKeep couldn't read the backup or write the new file.",
            )
        }
    }
}

fn is_damaged() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "The backup file is damaged or not complete.",
    )
}

#[cfg(test)]
mod tests {
    use zip::ZipArchive;

    use super::*;
    use crate::{
        backup_file::tests::{about, write},
        backup_sink::BackupFile,
    };
    use wpkeep_core::contracts::BackupSink;

    fn archive() -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        let mut add = |kind, name: &str, data: &[u8], link: &str| {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o640);
            header.set_mtime(1_700_000_000);
            if link.is_empty() {
                tar.append_data(&mut header, name, data).unwrap();
            } else {
                tar.append_link(&mut header, name, link).unwrap();
            }
        };
        let long = format!("./{}/é.txt", "long".repeat(40));
        add(EntryType::Directory, "./", b"", "");
        add(EntryType::Directory, "./uploads", b"", "");
        add(EntryType::Regular, "./uploads/a b.jpg", b"picture", "");
        add(
            EntryType::Link,
            "./uploads/same.jpg",
            b"",
            "./uploads/a b.jpg",
        );
        add(EntryType::Symlink, "./shared", b"", "/srv/shared");
        add(EntryType::Regular, &long, b"far away", "");
        tar.into_inner().unwrap()
    }

    fn content() -> BackupPart {
        BackupPart::Files {
            folder: "wp-content".to_owned(),
        }
    }

    fn text(zip: &mut ZipArchive<File>, name: &str) -> String {
        let mut text = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[tokio::test]
    async fn a_backup_becomes_a_normal_zip_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("backup");
        let target = folder.path().join("copy.zip");
        std::fs::write(&target, "from before").unwrap();
        let code = || RecoveryCode::parse("000G-40R4-0M30-E209-185G-R38E-1YK8").unwrap();
        let archive = archive();
        write(
            &path,
            &code(),
            &[(BackupPart::Database, b"-- dump"), (content(), &archive)],
        );

        let found = check_backup(&path, code(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!((found.files, found.links), (3, 1));
        assert_eq!(found.bytes, archive.len() as u64 + 7);
        assert_eq!(about_backup(&path, code()).await.unwrap(), about());

        save_backup_as_zip(&path, code(), &target, CancellationToken::new())
            .await
            .unwrap();
        let mut zip = ZipArchive::new(File::open(&target).unwrap()).unwrap();
        assert_eq!(text(&mut zip, "database.sql"), "-- dump");
        for name in ["a b.jpg", "same.jpg"] {
            let name = format!("files/wp-content/uploads/{name}");
            assert_eq!(text(&mut zip, &name), "picture");
        }
        let long = format!("files/wp-content/{}/é.txt", "long".repeat(40));
        assert_eq!(text(&mut zip, &long), "far away");
        assert!(text(&mut zip, "links.txt").ends_with("files/wp-content/shared -> /srv/shared\n"));

        // Cancelling leaves the older file alone, and nothing unfinished.
        let before = std::fs::read(&target).unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let error = save_backup_as_zip(&path, code(), &target, cancel)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(std::fs::read(&target).unwrap(), before);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        assert_eq!(inside("files", b"./a//b").unwrap().unwrap(), "files/a/b");
        assert_eq!(inside("files", b"./").unwrap(), None);
        for bad in [&b"../a"[..], b"./a/../../b", b"/etc/passwd"] {
            assert!(inside("files", bad).is_err());
        }
    }

    #[tokio::test]
    async fn a_backup_without_a_whole_database_or_archive_fails_the_check() {
        let folder = tempfile::tempdir().unwrap();
        let code = || RecoveryCode::parse("000G-40R4-0M30-E209-185G-R38E-1YK8").unwrap();
        let archive = archive();
        let cut = &archive[..700];
        for (n, parts) in [
            vec![(content(), &archive[..])],
            vec![(BackupPart::Database, &b""[..])],
            vec![(BackupPart::Database, &b"x"[..]), (content(), cut)],
        ]
        .iter()
        .enumerate()
        {
            let path = folder.path().join(n.to_string());
            write(&path, &code(), parts);
            let result = check_backup(&path, code(), CancellationToken::new()).await;
            assert_eq!(result.unwrap_err().message, is_damaged().message, "{n}");
        }
    }

    #[tokio::test]
    async fn a_backup_is_written_as_it_arrives_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("site/a");
        let file = || BackupFile::create(path.clone(), RecoveryCode::random(), about());
        let first = file().await.unwrap();
        first.expect(Some(5)).await.unwrap();
        first.begin(BackupPart::Database).await.unwrap();
        first.write(b"abc".to_vec()).await.unwrap();
        // A second connection must not add to what the first one sent.
        assert!(first.expect(None).await.is_err());
        // A part is still open, so this can't be a whole backup.
        assert!(first.finish().await.is_err());
        first.discard().await;
        assert!(!path.exists());

        let second = file().await.unwrap();
        assert!(second.expect(Some(u64::MAX)).await.is_err());
        second.discard().await;

        let third = file().await.unwrap();
        third.expect(None).await.unwrap();
        third.begin(BackupPart::Database).await.unwrap();
        third.end().await.unwrap();
        let size = third.finish().await.unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), size);
        // Never over another backup.
        assert!(file().await.is_err());
    }
}
