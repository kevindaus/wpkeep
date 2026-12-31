//! Puts back what a change replaced or deleted. ADR 33 has the reasons.

use std::{collections::HashSet, sync::Mutex};

use async_trait::async_trait;
use futures_util::{TryStreamExt, stream::FuturesUnordered};
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpString};
use wpkeep_core::{
    contracts::{
        Effect, ErrorCode, FileSource, OldEntry, OldFilesCopy, OldFilesId, OldFilesReader, OldKind,
        Progress, Result, WpKeepError,
    },
    operations::{FileKind, FilesPutBackInput},
};

use super::{Changes, Expected, RIGHTS, Spot, Temporary, Trail, is_changed, is_root, is_taken};
use crate::{
    errors::{changing_error, is_answer, is_missing, reading_error},
    files::{Open, kind, rights},
};

/// Small files don't wait for each other, because each takes several answers.
const SMALL: usize = 512 * 1024;
const FILES_AT_ONCE: usize = 8;

/// The first file of a copy. Its last piece comes only once the whole copy
/// was intact.
struct OnlyFile {
    reader: Box<dyn OldFilesReader>,
    size: u64,
}

#[async_trait]
impl FileSource for OnlyFile {
    fn size(&self) -> u64 {
        self.size
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let piece = self.reader.read().await?;
        if piece.is_none() && self.reader.next().await?.is_some() {
            return Err(is_damaged());
        }
        Ok(piece)
    }
}

/// A file inside a folder. Nothing says before how large it is.
struct Rest<'a> {
    start: Mutex<Option<Vec<u8>>>,
    reader: Option<&'a dyn OldFilesReader>,
}

#[async_trait]
impl FileSource for Rest<'_> {
    fn size(&self) -> u64 {
        0
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let start = self.start.lock().ok().and_then(|mut start| start.take());
        match (start, self.reader) {
            (Some(start), _) => Ok(Some(start)),
            (None, Some(reader)) => reader.read().await,
            (None, None) => Ok(None),
        }
    }
}

impl Changes {
    /// Answers where the thing is kept that was there until now.
    pub async fn put_back(&self, wanted: &FilesPutBackInput) -> Result<Option<OldFilesId>> {
        let copy = self.history.open(wanted.old).await?;
        if copy.about.path != wanted.path {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This old version belongs in another place.",
            ));
        }
        let first = copy.reader.next().await?.ok_or_else(is_damaged)?;
        if !first.path.is_empty() {
            return Err(is_damaged());
        }
        if first.kind == OldKind::File {
            self.check_home(&wanted.path).await?;
            let expected = if wanted.replace {
                Expected::Any
            } else {
                Expected::Nothing
            };
            let source = OnlyFile {
                reader: copy.reader,
                size: copy.size,
            };
            let without_copy = wanted.without_copy;
            let saved = self
                .put(&wanted.path, &source, expected, without_copy, first.rights)
                .await?;
            return Ok(saved.old);
        }
        // All of it comes together under another name first.
        let mut trail = Trail::default();
        let prepare = async {
            self.tidy().await?;
            self.check_home(&wanted.path).await?;
            let spot = self.spot(&wanted.path).await?;
            if spot.about.is_some() {
                return Err(is_taken());
            }
            self.context.step("Putting it together on the server.");
            let temporary = self.temporary(&spot, None).await?;
            trail.temporary = Some(temporary.clone());
            self.rebuild(&spot, &temporary, first, &copy).await?;
            self.check_folder(&spot).await?;
            Ok((spot, temporary))
        };
        let outcome = match self.context.limit(Effect::None, prepare).await {
            Ok((spot, temporary)) => {
                self.context.step("Putting it in its place.");
                self.rename(&temporary.place, &spot.place).await
            }
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => {
                if let Some(temporary) = &trail.temporary {
                    let _ = self.history.settle(&temporary.path).await;
                }
                Ok(None)
            }
            Err(error) => {
                if error.effect == Effect::None {
                    self.undo(trail).await;
                }
                Err(error)
            }
        }
    }

    /// The folder that it was in can be gone as well.
    async fn check_home(&self, path: &str) -> Result<()> {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        match self.files.locate(folder).await {
            Err(error) if is_missing(&error) => Err(WpKeepError::harmless(
                ErrorCode::FilesystemError,
                "The folder it was in isn't there any more. Put that back first, or make it again.",
            )),
            Err(error) => Err(reading_error(&error)),
            Ok(real) => real.map(|_| ()),
        }
    }

    async fn rebuild(
        &self,
        spot: &Spot,
        temporary: &Temporary,
        first: OldEntry,
        copy: &OldFilesCopy,
    ) -> Result<()> {
        let mut folders = Vec::new();
        let mut known = HashSet::new();
        let mut waiting = FuturesUnordered::new();
        let mut done = 0;
        let mut next = Some(first);
        while let Some(entry) = next {
            let place = if entry.path.is_empty() {
                temporary.place.clone()
            } else {
                check_path(&entry.path, &known)?;
                temporary.place.join(&entry.path)
            };
            match entry.kind {
                OldKind::Folder => {
                    self.new_folder(&place).await?;
                    known.insert(entry.path);
                    folders.push((place, entry.rights));
                }
                OldKind::Link { target } => {
                    let target = self.link_target(spot, &entry.path, target).await?;
                    self.new_link(&place, target).await?;
                }
                // Only a copy of a single file starts with one.
                OldKind::File if entry.path.is_empty() => return Err(is_damaged()),
                OldKind::File => {
                    let mut start = Vec::new();
                    let mut is_all = false;
                    while start.len() <= SMALL && !is_all {
                        match copy.reader.read().await? {
                            Some(piece) => start.extend(piece),
                            None => is_all = true,
                        }
                    }
                    if is_all {
                        while waiting.len() >= FILES_AT_ONCE {
                            done += waiting.try_next().await?.unwrap_or(0);
                        }
                        waiting.push(self.new_file(place, entry.rights, start, None));
                    } else {
                        let reader = Some(copy.reader.as_ref());
                        done += self.new_file(place, entry.rights, start, reader).await?;
                    }
                    self.context.report(Progress {
                        phase: "Putting it back".to_owned(),
                        done: Some(done),
                        total: Some(copy.size),
                    });
                }
            }
            next = copy.reader.next().await?;
        }
        while waiting.try_next().await?.is_some() {}
        // Last, because some of them may not allow changes in the folder.
        for (place, wanted) in folders.into_iter().rev() {
            self.give_rights(&place, wanted.unwrap_or(0o755)).await?;
        }
        Ok(())
    }

    async fn new_folder(&self, place: &SftpString) -> Result<()> {
        let private = FileAttributes {
            permissions: Some(0o700),
            ..FileAttributes::empty()
        };
        let made = self.files.session.mkdir(place.clone(), private).await;
        made.map_err(|error| changing_error(&error))?;
        let about = self.files.look(place).await?.ok_or_else(is_changed)?;
        if about.uid == Some(0) {
            return Err(is_root());
        }
        Ok(())
    }

    /// Answers how many bytes it has.
    async fn new_file(
        &self,
        place: SftpString,
        wanted: Option<u32>,
        start: Vec<u8>,
        reader: Option<&dyn OldFilesReader>,
    ) -> Result<u64> {
        let session = &self.files.session;
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let private = FileAttributes {
            permissions: Some(0o600),
            ..FileAttributes::empty()
        };
        let opened = session.open(place.clone(), flags, private).await;
        let handle = opened.map_err(|error| changing_error(&error))?.handle;
        let open = Open::new(session.clone(), handle);
        let source = Rest {
            start: Mutex::new(Some(start)),
            reader,
        };
        let (_, bytes) = self.write(&open, &source, |_| {}).await?;
        open.close().await.map_err(|error| changing_error(&error))?;
        let written = self.files.look(&place).await?.ok_or_else(is_changed)?;
        if written.size != Some(bytes) {
            return Err(super::is_not_whole());
        }
        self.give_rights(&place, wanted.unwrap_or(0o644)).await?;
        Ok(bytes)
    }

    async fn new_link(&self, place: &SftpString, target: SftpString) -> Result<()> {
        // The standard names the link first. OpenSSH took them the other way
        // round, and every server and program has followed it since.
        let made = self.files.session.symlink(target, place.clone()).await;
        made.map_err(|error| changing_error(&error))?;
        match self.files.look(place).await? {
            Some(about) if kind(&about) == FileKind::Link => Ok(()),
            _ => Err(WpKeepError::harmless(
                ErrorCode::Unsupported,
                "This server doesn't let WPKeep make links, so it can't put this back.",
            )),
        }
    }

    /// Some servers told WPKeep where a link leads as seen by this account,
    /// which is elsewhere for WordPress. From the link's own folder it is the
    /// same for both.
    async fn link_target(&self, spot: &Spot, path: &[u8], target: Vec<u8>) -> Result<SftpString> {
        let original = if path.is_empty() {
            spot.place.clone()
        } else {
            spot.place.join(path)
        };
        let target = SftpString::from(target);
        if self.files.below_root(&target).is_none() {
            return Ok(target);
        }
        let inside = target
            .strip_prefix(spot.place.as_bytes())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"));
        // Otherwise it may be a complete path that only WordPress sees.
        if !inside && self.files.look(&target).await?.is_none() {
            return Ok(target);
        }
        Ok(SftpString::from(relative(&original, &target)))
    }

    async fn give_rights(&self, place: &SftpString, wanted: u32) -> Result<()> {
        let wanted = wanted & RIGHTS;
        let about = FileAttributes {
            permissions: Some(wanted),
            ..FileAttributes::empty()
        };
        // Some servers refuse, and others only pretend, so it is checked.
        match self.files.session.setstat(place.clone(), about).await {
            Err(error) if !is_answer(&error) => return Err(changing_error(&error)),
            _ => {}
        }
        let now = self.files.look(place).await?.ok_or_else(is_changed)?;
        if rights(&now).is_some_and(|now| (now ^ wanted) & RIGHTS != 0) {
            return Err(WpKeepError::harmless(
                ErrorCode::PermissionDenied,
                "The server doesn't let WPKeep set the rights that this had, so your site might not be able to read it.",
            ));
        }
        Ok(())
    }
}

/// Every name came from a server once. Its folder has to be one of this copy.
fn check_path(path: &[u8], known: &HashSet<Vec<u8>>) -> Result<()> {
    let at = path.iter().rposition(|byte| *byte == b'/');
    let (folder, name) = at.map_or((&path[..0], path), |at| (&path[..at], &path[at + 1..]));
    let is_below = !path.starts_with(b"/") && known.contains(folder);
    if is_below && !matches!(name, b"" | b"." | b"..") {
        Ok(())
    } else {
        Err(is_damaged())
    }
}

/// The way from the folder of `from` to `to`. Both are complete.
fn relative(from: &[u8], to: &[u8]) -> Vec<u8> {
    let parts = |path: &[u8]| -> Vec<Vec<u8>> {
        path.split(|byte| *byte == b'/')
            .filter(|part| !part.is_empty())
            .map(<[u8]>::to_vec)
            .collect()
    };
    let (mut from, to) = (parts(from), parts(to));
    from.pop();
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = vec![b"..".to_vec(); from.len() - same];
    let way = [up, to[same..].to_vec()].concat();
    if way.is_empty() {
        b".".to_vec()
    } else {
        way.join(&b'/')
    }
}

fn is_damaged() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep can't read this old version any more.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_keeps_leading_to_the_same_place() {
        for (from, to, way) in [
            ("/site/a/link", "/site/a/b.txt", "b.txt"),
            ("/site/a/link", "/site/c/d", "../c/d"),
            ("/link", "/a", "a"),
            ("/site/a/b/link", "/site", "../.."),
            ("/site/a/link", "/site/a", "."),
        ] {
            let found = relative(from.as_bytes(), to.as_bytes());
            assert_eq!(String::from_utf8(found).unwrap(), way, "{from}");
        }
    }

    #[test]
    fn a_name_can_not_lead_out_of_the_copy() {
        let known = HashSet::from([Vec::new(), b"a".to_vec()]);
        assert!(check_path(b"b", &known).is_ok());
        assert!(check_path(b"a/b", &known).is_ok());
        for bad in ["..", "a/..", "../b", "c/b", "/b", "a/"] {
            assert!(check_path(bad.as_bytes(), &known).is_err(), "{bad}");
        }
    }
}
