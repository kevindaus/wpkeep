use std::sync::Arc;

use futures_util::{StreamExt, future::try_join_all, stream};
use russh_sftp::{
    client::{Config, RawSftpSession, error::Error},
    protocol::{FileAttributes, FileMode, OpenFlags, SftpHandle, SftpString, StatusCode},
};
use wpkeep_core::{
    contracts::{ErrorCode, Result, SecretBytes, WpKeepError},
    operations::{FileEntry, FileKind, FileLink, LinkLeads, MOST_ENTRIES},
};
use wpkeep_ssh::SshConnection;

use crate::errors::{is_answer, is_missing, lost, outside, reading_error};

/// A server that says nothing for this long is gone.
const ANSWER_LIMIT_SECONDS: u64 = 60;
const LINKS_AT_ONCE: usize = 8;
/// Each link costs several questions to the server.
const MOST_LINKS: usize = 500;
const READ_AT_ONCE: u32 = 32 * 1024;

/// The files below one folder of a server. Nothing outside it can be reached,
/// also not through links.
#[derive(Clone)]
pub struct Files {
    session: Arc<RawSftpSession>,
    /// Without links in it, as the server itself gave it.
    root: SftpString,
}

/// Starts SFTP on a connection that has logged in.
pub async fn start(connection: &SshConnection) -> Result<Arc<RawSftpSession>> {
    let stream = connection.open_sftp().await?;
    let config = Config {
        request_timeout_secs: ANSWER_LIMIT_SECONDS,
        ..Config::default()
    };
    let session = RawSftpSession::new_with_config(stream, config);
    session.init().await.map_err(|error| {
        if connection.is_closed() {
            return lost();
        }
        tracing::info!(is_answer = is_answer(&error), "SFTP could not start");
        WpKeepError::harmless(
            ErrorCode::Unsupported,
            "The login works, but the server's SFTP doesn't. A login file that prints text can cause this. Ask your host.",
        )
    })?;
    Ok(Arc::new(session))
}

impl Files {
    /// `folder` may be a link itself, because hosts often move sites that way.
    pub async fn below(session: Arc<RawSftpSession>, folder: &str) -> Result<Self> {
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
        let (found, has_more) = self.read_folder(&folder).await?;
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

    /// Reads the beginning of a file, at most `most` bytes. Wiped after use,
    /// because WordPress keeps its passwords in files.
    pub async fn read_start(&self, path: &str, most: usize) -> Result<SecretBytes> {
        let place = self.follow(path).await?;
        // Opening a pipe would wait forever.
        if self.kind_of(&place).await? != FileKind::File {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This isn't a file.",
            ));
        }
        let handle = self
            .session
            .open(place, OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(|error| reading_error(&error))?
            .handle;
        let open = Open::new(self.session.clone(), handle);
        // Reserved at once, because growing would leave copies in memory.
        let mut bytes = Vec::with_capacity(most);
        while bytes.len() < most {
            let wanted = READ_AT_ONCE.min(u32::try_from(most - bytes.len()).unwrap_or(u32::MAX));
            let at = bytes.len() as u64;
            match self.session.read(open.handle.clone(), at, wanted).await {
                Ok(part) if part.data.is_empty() => break,
                Ok(part) => {
                    let part = SecretBytes::new(part.data);
                    let fits = part.expose().len().min(most - bytes.len());
                    bytes.extend_from_slice(&part.expose()[..fits]);
                }
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => break,
                Err(error) => {
                    drop(SecretBytes::new(bytes));
                    return Err(reading_error(&error));
                }
            }
        }
        Ok(SecretBytes::new(bytes))
    }

    /// Where a path really is, once every link is followed.
    async fn follow(&self, path: &str) -> Result<SftpString> {
        self.locate(path)
            .await
            .map_err(|error| reading_error(&error))?
    }

    /// The outer error comes from the server, and the inner one from WPKeep.
    async fn locate(&self, path: &str) -> Result<Result<SftpString>, Error> {
        if path.is_empty() {
            return Ok(Ok(self.root.clone()));
        }
        self.resolve(self.root.join(path)).await
    }

    async fn resolve(&self, place: SftpString) -> Result<Result<SftpString>, Error> {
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

    /// The part of a path after the root, or nothing if it is elsewhere.
    fn below_root<'a>(&self, real: &'a [u8]) -> Option<&'a [u8]> {
        let rest = real.strip_prefix(self.root.as_bytes())?;
        let at_a_border = rest.is_empty() || rest[0] == b'/' || self.root.ends_with(b"/");
        at_a_border.then_some(rest)
    }

    async fn kind_of(&self, place: &SftpString) -> Result<FileKind> {
        let about = self.session.stat(place.clone()).await;
        Ok(kind(&about.map_err(|error| reading_error(&error))?.attrs))
    }

    async fn read_folder(
        &self,
        folder: &SftpString,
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
            if found.len() > MOST_ENTRIES {
                found.truncate(MOST_ENTRIES);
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

fn kind(about: &FileAttributes) -> FileKind {
    // The type is a number in the upper bits, not a set of flags.
    match about.permissions.map(|bits| bits & 0o170_000) {
        Some(bits) if bits == FileMode::REG.bits() => FileKind::File,
        Some(bits) if bits == FileMode::DIR.bits() => FileKind::Folder,
        Some(bits) if bits == FileMode::LNK.bits() => FileKind::Link,
        _ => FileKind::Other,
    }
}

/// Something open on the server. It is closed when dropped, also when the user
/// cancels, because a server allows only so many.
struct Open {
    session: Arc<RawSftpSession>,
    handle: SftpHandle,
}

impl Open {
    fn new(session: Arc<RawSftpSession>, handle: SftpHandle) -> Self {
        Self { session, handle }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let (session, handle) = (self.session.clone(), self.handle.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = session.close(handle).await;
            });
        }
    }
}
