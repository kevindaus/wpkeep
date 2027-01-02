//! Reads a backup from this computer while it is being restored.

use std::{
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use tar::{Archive, Builder, EntryType};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;
use wpkeep_core::contracts::{BackupPart, BackupSource, ErrorCode, Result, WpKeepError};

use crate::{
    RecoveryCode,
    backup_export::{failed, open},
    backup_file::damaged,
};

const PIECE: usize = 256 * 1024;
/// Enough to keep the connection busy, and little enough for memory.
const WAITING_PIECES: usize = 16;

enum Piece {
    Begin(BackupPart),
    Data(Vec<u8>),
    End,
    /// The whole file was there and unchanged.
    Whole,
}

/// The parts of a backup file, read in a thread of its own.
pub struct BackupContent {
    pieces: Mutex<mpsc::Receiver<Result<Piece>>>,
}

impl BackupContent {
    #[must_use]
    pub fn open(path: &Path, code: RecoveryCode) -> Self {
        let path = path.to_owned();
        Self::read_with(move |pieces| read_all(&path, &code, pieces))
    }

    /// Only one plugin or theme: what is called `item` in the folder `plugins`
    /// or `themes`. It comes as one part, whose archive starts with `item`.
    #[must_use]
    pub fn open_one(path: &Path, code: RecoveryCode, folder: &'static str, item: &str) -> Self {
        let (path, item) = (path.to_owned(), item.to_owned());
        Self::read_with(move |pieces| read_one(&path, &code, folder, &item, pieces))
    }

    fn read_with(
        read: impl FnOnce(&mpsc::Sender<Result<Piece>>) -> Result<()> + Send + 'static,
    ) -> Self {
        let (pieces, waiting) = mpsc::channel(WAITING_PIECES);
        tokio::task::spawn_blocking(move || {
            let result = read(&pieces);
            // Nobody may be waiting any more.
            let _ = pieces.blocking_send(result.map(|()| Piece::Whole));
        });
        Self {
            pieces: Mutex::new(waiting),
        }
    }

    async fn piece(&self) -> Result<Piece> {
        let piece = self.pieces.lock().await.recv().await;
        piece.unwrap_or_else(|| Err(interrupted(&ErrorKind::Interrupted.into())))
    }
}

fn read_all(path: &Path, code: &RecoveryCode, pieces: &mpsc::Sender<Result<Piece>>) -> Result<()> {
    let send = |piece| send(pieces, piece);
    open(path, code)?
        .parts(|part, content| {
            send(Piece::Begin(part))?;
            loop {
                let mut data = Vec::with_capacity(PIECE);
                content.take(PIECE as u64).read_to_end(&mut data)?;
                if data.is_empty() {
                    return send(Piece::End);
                }
                send(Piece::Data(data))?;
            }
        })
        .map_err(|error| interrupted(&error))
}

/// What an archive has of the wanted plugin or theme.
#[derive(PartialEq, Eq)]
enum Found {
    Nothing,
    /// A link to another place, which the backup doesn't have.
    Link,
    Files,
}

fn read_one(
    path: &Path,
    code: &RecoveryCode,
    folder: &str,
    item: &str,
    pieces: &mpsc::Sender<Result<Piece>>,
) -> Result<()> {
    let mut found = Found::Nothing;
    let content = format!("wp-content/{folder}");
    open(path, code)?
        .parts(|part, data| {
            let BackupPart::Files { folder: place } = part else {
                return Ok(());
            };
            // The item's folder as seen from this part.
            let above = match place.as_str() {
                "" => content.as_str(),
                "wp-content" => folder,
                place if place == content => "",
                _ => return Ok(()),
            };
            if found == Found::Nothing {
                found = pick(data, above, item, pieces)?;
            }
            Ok(())
        })
        .map_err(|error| interrupted(&error))?;
    let message = match found {
        Found::Files => return Ok(()),
        Found::Nothing => "The backup doesn't have it.",
        Found::Link => "It is a link to another folder, which the backup doesn't have.",
    };
    Err(WpKeepError::harmless(ErrorCode::InvalidInput, message))
}

/// Sends a new archive with only the entries of `item`.
fn pick(
    data: &mut dyn Read,
    above: &str,
    item: &str,
    pieces: &mpsc::Sender<Result<Piece>>,
) -> io::Result<Found> {
    let inside = |path: &[u8]| -> io::Result<Option<PathBuf>> {
        let mut parts = path
            .split(|&byte| byte == b'/')
            .filter(|part| !matches!(*part, b"" | b"."))
            .collect::<Vec<_>>();
        if parts.contains(&&b".."[..]) {
            return Err(damaged());
        }
        let wanted = above.split('/').filter(|part| !part.is_empty());
        for (at, part) in wanted.clone().chain([item]).enumerate() {
            if parts.get(at).copied() != Some(part.as_bytes()) {
                return Ok(None);
            }
        }
        parts.drain(..wanted.count());
        to_path(&parts.join(&b'/')).map(Some)
    };
    let mut picked: Option<Builder<Pieces<'_>>> = None;
    for entry in Archive::new(data).entries()? {
        let mut entry = entry?;
        let Some(name) = inside(&entry.path_bytes())? else {
            continue;
        };
        let kind = entry.header().entry_type();
        if kind == EntryType::Symlink && name == Path::new(item) {
            return Ok(Found::Link);
        }
        let archive = match &mut picked {
            Some(archive) => archive,
            None => {
                send(
                    pieces,
                    Piece::Begin(BackupPart::Files {
                        folder: item.to_owned(),
                    }),
                )?;
                picked.insert(Builder::new(Pieces {
                    pieces,
                    held: Vec::new(),
                }))
            }
        };
        let mut header = entry.header().clone();
        match kind {
            EntryType::Link | EntryType::Symlink => {
                let target = entry.link_name_bytes().ok_or_else(damaged)?;
                let target = if kind == EntryType::Link {
                    // The same file under another name, which comes along too.
                    inside(&target)?.ok_or_else(damaged)?
                } else {
                    to_path(&target)?
                };
                archive.append_link(&mut header, name, target)?;
            }
            EntryType::Directory => archive.append_data(&mut header, name, io::empty())?,
            EntryType::Regular => {
                header.set_size(entry.size());
                archive.append_data(&mut header, name, &mut entry)?;
            }
            _ => {}
        }
    }
    let Some(archive) = picked else {
        return Ok(Found::Nothing);
    };
    archive.into_inner()?.flush()?;
    send(pieces, Piece::End)?;
    Ok(Found::Files)
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn to_path(bytes: &[u8]) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::OsStr::from_bytes(bytes).into())
}

#[cfg(not(unix))]
fn to_path(bytes: &[u8]) -> io::Result<PathBuf> {
    let text = std::str::from_utf8(bytes).map_err(|_| damaged())?;
    Ok(text.into())
}

fn send(pieces: &mpsc::Sender<Result<Piece>>, piece: Piece) -> io::Result<()> {
    pieces
        .blocking_send(Ok(piece))
        .map_err(|_| ErrorKind::Interrupted.into())
}

/// Sends what is written, a good amount at a time.
struct Pieces<'a> {
    pieces: &'a mpsc::Sender<Result<Piece>>,
    held: Vec<u8>,
}

impl Write for Pieces<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(data);
        if self.held.len() >= PIECE {
            self.flush()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.held.is_empty() {
            return Ok(());
        }
        send(self.pieces, Piece::Data(std::mem::take(&mut self.held)))
    }
}

fn interrupted(error: &io::Error) -> WpKeepError {
    failed(error, &CancellationToken::new())
}

#[async_trait]
impl BackupSource for BackupContent {
    async fn next(&self) -> Result<Option<BackupPart>> {
        loop {
            match self.piece().await? {
                Piece::Begin(part) => return Ok(Some(part)),
                Piece::Data(_) | Piece::End => {}
                Piece::Whole => return Ok(None),
            }
        }
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        match self.piece().await? {
            Piece::Data(data) => Ok(Some(data)),
            Piece::End => Ok(None),
            // Only asked for outside a part.
            Piece::Begin(_) | Piece::Whole => Err(interrupted(&ErrorKind::InvalidData.into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup_file::tests::write;

    #[tokio::test]
    async fn a_backup_comes_back_part_by_part_and_only_whole() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("backup");
        let code = || RecoveryCode::parse("000G-40R4-0M30-E209-185G-R38E-1YK8").unwrap();
        let files = |folder: &str| BackupPart::Files {
            folder: folder.to_owned(),
        };
        let long: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
        write(
            &path,
            &code(),
            &[
                (BackupPart::Database, &long),
                (files("a"), b"skipped"),
                (files("b"), b""),
            ],
        );

        let content = BackupContent::open(&path, code());
        assert_eq!(content.next().await.unwrap(), Some(BackupPart::Database));
        let mut read = Vec::new();
        while let Some(data) = content.read().await.unwrap() {
            read.extend(data);
        }
        assert_eq!(read, long);
        assert_eq!(content.next().await.unwrap(), Some(files("a")));
        assert_eq!(content.next().await.unwrap(), Some(files("b")));
        assert_eq!(content.read().await.unwrap(), None);
        assert_eq!(content.next().await.unwrap(), None);

        // A part that is there but damaged later never ends well.
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 1]).unwrap();
        let content = BackupContent::open(&path, code());
        assert!(content.next().await.unwrap().is_some());
        while let Ok(part) = content.next().await {
            assert!(
                part.is_some(),
                "a damaged file must not end like a whole one"
            );
        }

        let other = BackupContent::open(&path, RecoveryCode::random());
        assert!(other.next().await.is_err());
    }

    #[tokio::test]
    async fn one_plugin_comes_out_of_any_kind_of_backup() {
        let long = "long".repeat(40);
        let archive = |above: &str| {
            let mut tar = Builder::new(Vec::new());
            let mut add = |kind, name: &str, data: &[u8], link: &str| {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(kind);
                header.set_size(data.len() as u64);
                header.set_mode(0o640);
                let name = format!("./{above}{name}");
                if link.is_empty() {
                    tar.append_data(&mut header, name, data).unwrap();
                } else {
                    tar.append_link(&mut header, name, link).unwrap();
                }
            };
            add(EntryType::Regular, "shop-more/a.php", b"other", "");
            add(EntryType::Regular, "deep/shop/a.php", b"other", "");
            add(EntryType::Directory, "shop/", b"", "");
            add(EntryType::Regular, "shop/a.php", b"wanted", "");
            add(
                EntryType::Link,
                "shop/b.php",
                b"",
                &format!("./{above}shop/a.php"),
            );
            add(EntryType::Symlink, "shop/c", b"", "../../else");
            add(
                EntryType::Regular,
                &format!("shop/{long}"),
                &[7; 600_000],
                "",
            );
            add(EntryType::Regular, "single.php", b"alone", "");
            add(EntryType::Symlink, "linked", b"", "/srv/linked");
            tar.into_inner().unwrap()
        };
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("backup");
        let code = || RecoveryCode::parse("000G-40R4-0M30-E209-185G-R38E-1YK8").unwrap();
        for (place, above) in [
            ("", "wp-content/plugins/"),
            ("wp-content", "plugins/"),
            ("wp-content/plugins", ""),
        ] {
            let _ = std::fs::remove_file(&path);
            let files = |folder: &str| BackupPart::Files {
                folder: folder.to_owned(),
            };
            let archive = archive(above);
            write(
                &path,
                &code(),
                &[
                    (BackupPart::Database, b"-- dump"),
                    (files(place), &archive),
                    (files("wp-content/uploads"), &archive),
                ],
            );
            let read = async |item: &str| -> Result<Vec<String>> {
                let content = BackupContent::open_one(&path, code(), "plugins", item);
                let Some(_) = content.next().await? else {
                    panic!("nothing came");
                };
                let mut data = Vec::new();
                while let Some(piece) = content.read().await? {
                    data.extend(piece);
                }
                assert_eq!(content.next().await?, None);
                let mut names = Vec::new();
                for entry in Archive::new(&data[..]).entries().unwrap() {
                    let mut entry = entry.unwrap();
                    assert_eq!(entry.header().mode().unwrap(), 0o640);
                    let mut text = Vec::new();
                    entry.read_to_end(&mut text).unwrap();
                    let size = text.len();
                    let link = entry.link_name().unwrap().unwrap_or_default();
                    let path = entry.path().unwrap();
                    names.push(format!("{} {size} {}", path.display(), link.display()));
                }
                Ok(names)
            };
            assert_eq!(
                read("shop").await.unwrap(),
                [
                    "shop 0 ".to_owned(),
                    "shop/a.php 6 ".to_owned(),
                    "shop/b.php 0 shop/a.php".to_owned(),
                    "shop/c 0 ../../else".to_owned(),
                    format!("shop/{long} 600000 "),
                ],
                "{place}"
            );
            assert_eq!(read("single.php").await.unwrap(), ["single.php 5 "]);
            for (item, reason) in [("sho", "doesn't have it"), ("linked", "is a link")] {
                let error = read(item).await.unwrap_err();
                assert!(error.message.contains(reason), "{item}: {error:?}");
            }
        }
    }
}
