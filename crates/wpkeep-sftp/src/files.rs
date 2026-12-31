use std::{ops::Deref, pin::pin, sync::Arc};

use futures_util::{Stream, StreamExt, future::try_join_all, stream};
use russh_sftp::{
    client::{Config, RawSftpSession, error::Error},
    extensions::{FSYNC, POSIX_RENAME},
    protocol::{FileAttributes, FileMode, OpenFlags, SftpHandle, SftpString, StatusCode},
};
use wpkeep_core::{
    contracts::{ErrorCode, Result, SecretBytes, WpKeepError},
    operations::{FileEntry, FileKind, FileLink, LinkLeads, MOST_ENTRIES, is_private},
};
use wpkeep_ssh::SshConnection;

use crate::errors::{is_answer, is_missing, lost, outside, reading_error};

/// A server that says nothing for this long is gone.
const ANSWER_LIMIT_SECONDS: u64 = 60;
const LINKS_AT_ONCE: usize = 8;
/// Each link costs several questions to the server.
const MOST_LINKS: usize = 500;
/// Every server gives this much at once.
const PIECE: u64 = 32 * 1024;
const PIECES_AT_ONCE: usize = 16;

/// SFTP on one connection, and what this server can do beyond the basics.
pub struct Server {
    session: RawSftpSession,
    /// Puts one file in the place of another in a single step.
    pub can_switch: bool,
    /// Writes a file to the disk before it goes on.
    pub can_sync: bool,
}

impl Deref for Server {
    type Target = RawSftpSession;

    fn deref(&self) -> &RawSftpSession {
        &self.session
    }
}

/// The files below one folder of a server. Nothing outside it can be reached,
/// also not through links.
#[derive(Clone)]
pub struct Files {
    pub(crate) session: Arc<Server>,
    /// Without links in it, as the server itself gave it.
    pub(crate) root: SftpString,
}

/// Starts SFTP on a connection that has logged in.
pub async fn start(connection: &SshConnection) -> Result<Arc<Server>> {
    let stream = connection.open_sftp().await?;
    let config = Config {
        request_timeout_secs: ANSWER_LIMIT_SECONDS,
        ..Config::default()
    };
    let session = RawSftpSession::new_with_config(stream, config);
    let version = session.init().await.map_err(|error| {
        if connection.is_closed() {
            return lost();
        }
        tracing::info!(is_answer = is_answer(&error), "SFTP could not start");
        WpKeepError::harmless(
            ErrorCode::Unsupported,
            "The login works, but the server's SFTP doesn't. A login file that prints text can cause this. Ask your host.",
        )
    })?;
    let offers = |name| version.extensions.contains_key(name);
    Ok(Arc::new(Server {
        session,
        can_switch: offers(POSIX_RENAME),
        can_sync: offers(FSYNC),
    }))
}

impl Files {
    /// `folder` may be a link itself, because hosts often move sites that way.
    pub async fn below(session: Arc<Server>, folder: &str) -> Result<Self> {
        let root = real_path(&session, SftpString::from(folder))
            .await
            .map_err(|error| reading_error(&error))?;
        let files = Self { session, root };
        if files.kind_of(&files.root).await? == FileKind::Folder {
            Ok(files)
        } else {
            Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "The site's folder isn't a folder.",
            ))
        }
    }

    /// The complete path of a folder, or nothing if it isn't text.
    pub async fn real_folder(&self, path: &str) -> Result<Option<String>> {
        Ok(self.follow(path).await?.into_string().ok())
    }

    /// What is in a folder, and whether there is more than that.
    pub async fn list(&self, path: &str) -> Result<(Vec<FileEntry>, bool)> {
        let folder = self.follow(path).await?;
        let (found, has_more) = self.read_folder(&folder, MOST_ENTRIES).await?;
        let mut links = 0;
        let questions = found.into_iter().map(|(name, about)| {
            links += usize::from(kind(&about) == FileKind::Link);
            let follow = links <= MOST_LINKS;
            let place = folder.join(&name);
            async move { self.entry(&name, &place, &about, follow).await }
        });
        // Only links wait for an answer here.
        let mut answers = stream::iter(questions.collect::<Vec<_>>()).buffered(LINKS_AT_ONCE);
        let mut entries = Vec::new();
        while let Some(entry) = answers.next().await {
            entries.push(entry?);
        }
        Ok((entries, has_more))
    }

    /// Nothing if there is no such file. A link is described, not followed.
    pub async fn info(&self, path: &str) -> Result<Option<FileEntry>> {
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let parent = match self.locate(parent).await {
            Ok(parent) => parent?,
            Err(error) if is_missing(&error) => return Ok(None),
            Err(error) => return Err(reading_error(&error)),
        };
        let place = if name.is_empty() {
            parent
        } else {
            parent.join(name)
        };
        match self.session.lstat(place.clone()).await {
            Ok(about) => {
                let name = SftpString::from(name);
                self.entry(&name, &place, &about.attrs, true)
                    .await
                    .map(Some)
            }
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(reading_error(&error)),
        }
    }

    /// Finds a file and opens it. A link is followed inside the site's folder.
    pub async fn open(&self, path: &str) -> Result<OpenFile> {
        self.open_at(self.follow(path).await?).await
    }

    /// `place` must have come from [`Self::follow`] or from inside a folder
    /// that did.
    pub(crate) async fn open_at(&self, place: SftpString) -> Result<OpenFile> {
        let about = self.session.stat(place.clone()).await;
        let about = about.map_err(|error| reading_error(&error))?.attrs;
        // Opening a pipe would wait forever.
        if kind(&about) != FileKind::File {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This isn't a file.",
            ));
        }
        let handle = self
            .session
            .open(place.clone(), OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(|error| reading_error(&error))?
            .handle;
        let below = self.below_root(&place).unwrap_or(&place);
        Ok(OpenFile {
            open: Open::new(self.session.clone(), handle),
            is_private: is_private(&String::from_utf8_lossy(below)),
            size: about.size.unwrap_or(0),
        })
    }

    /// Reads the beginning of a file, at most `most` bytes.
    pub async fn read_start(&self, path: &str, most: usize) -> Result<SecretBytes> {
        self.open(path).await?.read_start(most).await
    }

    /// Where a path really is, once every link is followed.
    pub(crate) async fn follow(&self, path: &str) -> Result<SftpString> {
        self.locate(path)
            .await
            .map_err(|error| reading_error(&error))?
    }

    /// The outer error comes from the server, and the inner one from WPKeep.
    pub(crate) async fn locate(&self, path: &str) -> Result<Result<SftpString>, Error> {
        if path.is_empty() {
            return Ok(Ok(self.root.clone()));
        }
        self.resolve(self.root.join(path)).await
    }

    pub(crate) async fn resolve(&self, place: SftpString) -> Result<Result<SftpString>, Error> {
        let real = real_path(&self.session, place).await?;
        let Some(below) = self.below_root(&real) else {
            return Ok(Err(outside()));
        };
        // Some servers only tidy up the text of a path and leave links in it.
        let mut parts = Vec::new();
        let mut place = self.root.clone();
        for name in below
            .split(|byte| *byte == b'/')
            .filter(|name| !name.is_empty())
        {
            if matches!(name, b"." | b"..") {
                return Ok(Err(outside()));
            }
            place = place.join(name);
            parts.push(self.session.lstat(place.clone()));
        }
        let has_link = try_join_all(parts)
            .await?
            .iter()
            .any(|part| kind(&part.attrs) == FileKind::Link);
        Ok(if has_link { Err(outside()) } else { Ok(real) })
    }

    /// What is in a place, without following a link.
    pub(crate) async fn look(&self, place: &SftpString) -> Result<Option<FileAttributes>> {
        match self.session.lstat(place.clone()).await {
            Ok(about) => Ok(Some(about.attrs)),
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(reading_error(&error)),
        }
    }

    /// Whether a folder is still where it was, and no link by now.
    pub(crate) async fn check_real(&self, folder: &SftpString) -> Result<()> {
        let real = self.resolve(folder.clone()).await;
        let real = real.map_err(|error| reading_error(&error))??;
        if real == *folder {
            Ok(())
        } else {
            Err(outside())
        }
    }

    /// The part of a path after the root, or nothing if it is elsewhere.
    pub(crate) fn below_root<'a>(&self, real: &'a [u8]) -> Option<&'a [u8]> {
        let rest = real.strip_prefix(self.root.as_bytes())?;
        let at_a_border = rest.is_empty() || rest[0] == b'/' || self.root.ends_with(b"/");
        at_a_border.then_some(rest)
    }

    async fn kind_of(&self, place: &SftpString) -> Result<FileKind> {
        let about = self.session.stat(place.clone()).await;
        Ok(kind(&about.map_err(|error| reading_error(&error))?.attrs))
    }

    /// At most `most` names, and whether there are more.
    pub(crate) async fn read_folder(
        &self,
        folder: &SftpString,
        most: usize,
    ) -> Result<(Vec<(SftpString, FileAttributes)>, bool)> {
        let handle = self
            .session
            .opendir(folder.clone())
            .await
            .map_err(|error| reading_error(&error))?
            .handle;
        let open = Open::new(self.session.clone(), handle);
        let mut found = Vec::new();
        loop {
            match self.session.readdir(open.handle.clone()).await {
                Ok(part) => found.extend(
                    part.files
                        .into_iter()
                        .map(|file| (file.filename, file.attrs))
                        .filter(|(name, _)| !matches!(name.as_bytes(), b"." | b"..")),
                ),
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => {
                    return Ok((found, false));
                }
                Err(error) => return Err(reading_error(&error)),
            }
            if found.len() > most {
                found.truncate(most);
                return Ok((found, true));
            }
        }
    }

    async fn entry(
        &self,
        name: &SftpString,
        place: &SftpString,
        about: &FileAttributes,
        follow: bool,
    ) -> Result<FileEntry> {
        let kind = kind(about);
        let link = match kind {
            FileKind::Link if follow => Some(self.link(place).await?),
            FileKind::Link => Some(FileLink {
                target: String::new(),
                leads: LinkLeads::Unchecked,
            }),
            _ => None,
        };
        Ok(FileEntry {
            name: name.to_string_lossy().into_owned(),
            is_exact_name: name.to_str().is_ok(),
            kind,
            size: about.size,
            modified: about.mtime,
            rights: about.permissions.map(|bits| bits & 0o7777),
            link,
        })
    }

    async fn link(&self, place: &SftpString) -> Result<FileLink> {
        let target = match self.session.readlink(place.clone()).await {
            Ok(answer) => answer
                .files
                .first()
                .map(|file| file.filename.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Err(error) if is_answer(&error) => String::new(),
            Err(error) => return Err(reading_error(&error)),
        };
        let leads = match self.leads(place).await {
            Ok(leads) => leads,
            // Leads to nothing, in a circle, or where nobody may look.
            Err(error) if is_answer(&error) => LinkLeads::Nowhere,
            Err(error) => return Err(reading_error(&error)),
        };
        Ok(FileLink { target, leads })
    }

    async fn leads(&self, place: &SftpString) -> Result<LinkLeads, Error> {
        let Ok(real) = self.resolve(place.clone()).await? else {
            return Ok(LinkLeads::Outside);
        };
        let about = self.session.stat(real).await?.attrs;
        Ok(match kind(&about) {
            FileKind::Folder => LinkLeads::ToFolder,
            _ => LinkLeads::ToFile,
        })
    }
}

async fn real_path(session: &RawSftpSession, place: SftpString) -> Result<SftpString, Error> {
    let answer = session.realpath(place).await?;
    let real = answer.files.into_iter().next().map(|file| file.filename);
    real.filter(|real| real.starts_with(b"/"))
        .ok_or(Error::UnexpectedPacket)
}

pub(crate) fn kind(about: &FileAttributes) -> FileKind {
    // The type is a number in the upper bits, not a set of flags.
    match about.permissions.map(|bits| bits & 0o170_000) {
        Some(bits) if bits == FileMode::REG.bits() => FileKind::File,
        Some(bits) if bits == FileMode::DIR.bits() => FileKind::Folder,
        Some(bits) if bits == FileMode::LNK.bits() => FileKind::Link,
        _ => FileKind::Other,
    }
}

/// How many bytes a file has. Nothing else counts.
pub(crate) fn size(about: &FileAttributes) -> u64 {
    match kind(about) {
        FileKind::File => about.size.unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn rights(about: &FileAttributes) -> Option<u32> {
    about.permissions.map(|rights| rights & 0o7777)
}

pub struct OpenFile {
    open: Open,
    /// Goes by the file itself, also when a link led to it.
    pub is_private: bool,
    pub size: u64,
}

impl OpenFile {
    /// At most `most` bytes. Wiped after use, because WordPress keeps its
    /// passwords in files.
    pub async fn read_start(&self, most: usize) -> Result<SecretBytes> {
        let wanted = self.size.min(most as u64);
        // Reserved at once, because growing would leave copies in memory.
        let mut bytes = Vec::with_capacity(usize::try_from(wanted).unwrap_or(most));
        let mut pieces = pin!(self.pieces(wanted));
        while let Some(piece) = pieces.next().await {
            match piece {
                Ok(piece) => bytes.extend_from_slice(SecretBytes::new(piece).expose()),
                Err(error) => {
                    drop(SecretBytes::new(bytes));
                    return Err(error);
                }
            }
        }
        Ok(SecretBytes::new(bytes))
    }

    /// The first `size` bytes in order. Asks for several pieces at once, so
    /// that a distant server isn't slow. Shorter if the file is.
    pub fn pieces(&self, size: u64) -> impl Stream<Item = Result<Vec<u8>>> + Send + '_ {
        let count = size.div_ceil(PIECE);
        stream::iter((0..count).map(move |number| {
            let from = number * PIECE;
            self.piece(from, (size - from).min(PIECE))
        }))
        .buffered(PIECES_AT_ONCE)
    }

    async fn piece(&self, from: u64, size: u64) -> Result<Vec<u8>> {
        let Open {
            session, handle, ..
        } = &self.open;
        let mut piece = Vec::new();
        while (piece.len() as u64) < size {
            let have = piece.len() as u64;
            let wanted = u32::try_from(size - have).unwrap_or(u32::MAX);
            match session.read(handle.clone(), from + have, wanted).await {
                Ok(part) if part.data.is_empty() => break,
                // Never more than asked for, whatever the server says.
                Ok(part) if part.data.len() as u64 > size - have => {
                    return Err(reading_error(&Error::UnexpectedPacket));
                }
                Ok(part) if piece.is_empty() => piece = part.data,
                Ok(part) => piece.extend(part.data),
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => break,
                Err(error) => return Err(reading_error(&error)),
            }
        }
        Ok(piece)
    }
}

/// Something open on the server. It is closed when dropped, also when the user
/// cancels, because a server allows only so many.
pub(crate) struct Open {
    pub session: Arc<Server>,
    pub handle: SftpHandle,
    is_closed: bool,
}

impl Open {
    pub fn new(session: Arc<Server>, handle: SftpHandle) -> Self {
        Self {
            session,
            handle,
            is_closed: false,
        }
    }

    /// Waits until it is closed. For a new file, only this shows that all of
    /// it was written.
    pub async fn close(mut self) -> Result<(), Error> {
        self.is_closed = true;
        let handle = self.handle.clone();
        self.session.close(handle).await.map(|_| ())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if self.is_closed {
            return;
        }
        let (session, handle) = (self.session.clone(), self.handle.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = session.close(handle).await;
            });
        }
    }
}
