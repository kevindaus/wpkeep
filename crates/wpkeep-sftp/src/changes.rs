//! Changes the files of a site. ADR 30 has the reasons for the order of the
//! steps.

mod putting_back;

use std::{
    collections::HashSet,
    pin::pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures_util::{StreamExt, TryStreamExt, stream};
use russh_sftp::{
    client::error::Error,
    protocol::{FileAttributes, OpenFlags, SftpString, StatusCode},
};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use wpkeep_core::{
    contracts::{
        Effect, ErrorCode, FileChange, FileHistory, FileSource, OldEntry, OldFiles, OldFilesId,
        OldFilesWriter, OldKind, Progress, Result, RunContext, UnfinishedFile, WpKeepError,
    },
    operations::{FileKind, FileSaved, LARGEST_COPY, LARGEST_TEXT},
};

use crate::{
    config_file::hex,
    deletion::{Doomed, remove_all, walk},
    errors::{
        changed, changing_error, is_answer, is_missing, may_have_changed, outside, reading_error,
    },
    files::{Files, Open, kind, rights, size},
};

/// Every server takes this much at once.
const PIECE: usize = 32 * 1024;
const PIECES_AT_ONCE: usize = 16;
/// Tidying up must not hold up the answer when the server is gone.
const TIDY_LIMIT: Duration = Duration::from_secs(10);
const START_OF_TEMPORARY: &str = ".wpkeep-";
const RIGHTS: u32 = 0o777;

/// Temporary names in use right now, so that one change never tidies up
/// another that still runs.
pub type InUse = Arc<Mutex<HashSet<String>>>;

/// Makes changes for one run.
pub struct Changes {
    pub files: Files,
    pub history: Arc<dyn FileHistory>,
    pub context: RunContext,
    pub in_use: InUse,
}

/// Where a change happens.
struct Spot {
    /// The real folder it is in, without links.
    folder: SftpString,
    place: SftpString,
    /// The same in the site's folder.
    path: String,
    /// What is there now.
    about: Option<FileAttributes>,
}

/// What is left to clean up if the change doesn't happen.
#[derive(Default)]
struct Trail {
    temporary: Option<Temporary>,
    old: Option<OldFilesId>,
}

/// A name for a new file until it is complete.
#[derive(Clone)]
struct Temporary {
    place: SftpString,
    path: String,
    _in_use: Arc<UsedName>,
}

struct UsedName {
    name: String,
    in_use: InUse,
}

impl Drop for UsedName {
    fn drop(&mut self) {
        let mut names = self.in_use.lock().unwrap_or_else(PoisonError::into_inner);
        names.remove(&self.name);
    }
}

/// What the user expects to be in a place.
pub enum Expected<'a> {
    Nothing,
    /// The version with this hash.
    Version(&'a str),
    /// Anything, because the user agreed to replace it.
    Any,
}

impl Changes {
    /// Puts a file in a place, so that at any time the old one or the new one
    /// is there. `rights` are for a new file, which otherwise gets what its
    /// folder suggests.
    pub async fn put(
        &self,
        path: &str,
        source: &dyn FileSource,
        expected: Expected<'_>,
        without_copy: bool,
        rights: Option<u32>,
    ) -> Result<FileSaved> {
        let mut trail = Trail::default();
        let prepare = async {
            let agreed = (&expected, without_copy);
            self.prepare(path, source, agreed, rights, &mut trail).await
        };
        let outcome = match self.context.limit(Effect::None, prepare).await {
            // From here on nothing stops it half-way.
            Ok((spot, temporary, hash)) => {
                self.context.step("Putting the file in its place.");
                self.switch(&spot, &temporary).await.map(|()| hash)
            }
            Err(error) => Err(error),
        };
        match outcome {
            Ok(hash) => {
                if let Some(temporary) = &trail.temporary {
                    let _ = self.history.settle(&temporary.path).await;
                }
                Ok(FileSaved {
                    hash,
                    old: trail.old,
                })
            }
            Err(error) => {
                if error.effect == Effect::None {
                    self.undo(trail).await;
                }
                Err(error)
            }
        }
    }

    /// Everything up to the moment in which the site changes.
    async fn prepare(
        &self,
        path: &str,
        source: &dyn FileSource,
        (expected, without_copy): (&Expected<'_>, bool),
        rights: Option<u32>,
        trail: &mut Trail,
    ) -> Result<(Spot, Temporary, String)> {
        self.tidy().await?;
        let mut spot = self.spot(path).await?;
        match (&spot.about, expected) {
            (Some(_), Expected::Nothing) => return Err(is_taken()),
            (None, Expected::Version(_)) => return Err(is_gone()),
            _ => {}
        }
        if spot.kind() == Some(FileKind::Link) {
            // The link stays, and the file it leads to is replaced.
            spot = self.spot_of(&self.files.follow(path).await?).await?;
        }
        let mut old_hash = None;
        if let Some(about) = &spot.about {
            if kind(about) != FileKind::File {
                return Err(is_taken());
            }
            let (hash, old) = self.keep_replaced(&spot, expected, without_copy).await?;
            old_hash = hash;
            trail.old = old;
        }

        let temporary = self.temporary(&spot, None).await?;
        trail.temporary = Some(temporary.clone());
        let hash = self.fill(&spot, &temporary, source, rights).await?;

        // The upload can have taken hours.
        self.check_folder(&spot).await?;
        let now = self.files.look(&spot.place).await?;
        let is_same = match (&spot.about, &now) {
            (None, None) => true,
            (Some(then), Some(now)) => {
                (then.size, then.mtime, kind(then)) == (now.size, now.mtime, kind(now))
            }
            _ => false,
        };
        // A change within the same second shows only in the content.
        let is_same = is_same
            && match old_hash {
                Some(hash) if spot.size() <= LARGEST_TEXT as u64 => {
                    self.hash_of(&spot.place).await? == hash
                }
                _ => true,
            };
        if !is_same {
            return Err(is_changed());
        }
        Ok((spot, temporary, hash))
    }

    /// Copies the file that is about to be replaced to this computer. Answers
    /// its hash, if it was read.
    async fn keep_replaced(
        &self,
        spot: &Spot,
        expected: &Expected<'_>,
        without_copy: bool,
    ) -> Result<(Option<String>, Option<OldFilesId>)> {
        let size = spot.size();
        if without_copy && size > LARGEST_COPY {
            return Ok((None, None));
        }
        if size > LARGEST_COPY {
            return Err(is_too_large_to_keep());
        }
        self.context
            .step("Keeping the old version on this computer.");
        let about = OldFiles {
            path: spot.path.clone(),
            change: FileChange::Replaced,
        };
        let copy = self.history.begin(about, size).await?;
        copy.begin(OldEntry {
            path: Vec::new(),
            kind: OldKind::File,
            rights: spot.rights(),
        })
        .await?;
        let (hash, bytes) = self.copy(&spot.place, copy.as_ref()).await?;
        if bytes != size || matches!(expected, Expected::Version(wanted) if *wanted != hash) {
            return Err(is_changed());
        }
        Ok((Some(hash), Some(copy.keep().await?)))
    }

    async fn copy(&self, place: &SftpString, to: &dyn OldFilesWriter) -> Result<(String, u64)> {
        let file = self.files.open_at(place.clone()).await?;
        let mut hash = Sha256::new();
        let mut bytes = 0;
        let mut pieces = pin!(file.pieces(file.size));
        while let Some(piece) = pieces.next().await {
            let piece = piece?;
            hash.update(&piece);
            bytes += piece.len() as u64;
            to.write(piece).await?;
        }
        Ok((hex(hash.finalize()), bytes))
    }

    async fn hash_of(&self, place: &SftpString) -> Result<String> {
        let file = self.files.open_at(place.clone()).await?;
        let bytes = file.read_start(LARGEST_TEXT).await?;
        Ok(hex(Sha256::digest(bytes.expose())))
    }

    /// Writes the new file under its temporary name and checks it. Answers its
    /// hash.
    async fn fill(
        &self,
        spot: &Spot,
        temporary: &Temporary,
        source: &dyn FileSource,
        rights: Option<u32>,
    ) -> Result<String> {
        let session = &self.files.session;
        // Nobody else can read it, and nothing that is there is opened.
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let private = FileAttributes {
            permissions: Some(0o600),
            ..FileAttributes::empty()
        };
        let opened = session.open(temporary.place.clone(), flags, private).await;
        let handle = opened.map_err(|error| changing_error(&error))?.handle;
        let open = Open::new(session.clone(), handle);
        let created = self
            .files
            .look(&temporary.place)
            .await?
            .ok_or_else(is_changed)?;
        self.set_owner(spot, temporary, &created).await?;

        let size = source.size();
        let sent = self.write(&open, source, |done| {
            self.context.report(Progress {
                phase: "Uploading".to_owned(),
                done: Some(done),
                total: Some(size),
            });
        });
        let (hash, bytes) = sent.await?;
        if bytes != size {
            return Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "The file on this computer changed while WPKeep sent it. Try again.",
            ));
        }
        if session.can_sync {
            let synced = session.fsync(open.handle.clone()).await;
            synced.map_err(|error| changing_error(&error))?;
        }
        open.close().await.map_err(|error| changing_error(&error))?;

        let written = self
            .files
            .look(&temporary.place)
            .await?
            .ok_or_else(is_changed)?;
        let is_whole = written.size == Some(bytes)
            && (bytes > LARGEST_TEXT as u64 || self.hash_of(&temporary.place).await? == hash);
        if !is_whole {
            return Err(is_not_whole());
        }
        self.set_rights(spot, temporary, rights).await?;
        Ok(hash)
    }

    /// Answers the hash and how many bytes there were.
    async fn write(
        &self,
        open: &Open,
        source: &dyn FileSource,
        on_progress: impl Fn(u64) + Send,
    ) -> Result<(String, u64)> {
        let mut hash = Sha256::new();
        let mut sent = 0;
        let mut done = 0;
        let mut waiting = stream::FuturesUnordered::new();
        while let Some(data) = source.read().await? {
            hash.update(&data);
            for piece in data.chunks(PIECE) {
                while waiting.len() >= PIECES_AT_ONCE {
                    done += waiting.try_next().await?.unwrap_or(0);
                    on_progress(done);
                }
                let (at, piece) = (sent, piece.to_vec());
                let length = piece.len() as u64;
                sent += length;
                waiting.push(async move {
                    let written = open.session.write(open.handle.clone(), at, piece).await;
                    written
                        .map(|_| length)
                        .map_err(|error| changing_error(&error))
                });
            }
        }
        while waiting.try_next().await?.is_some() {}
        Ok((hex(hash.finalize()), sent))
    }

    /// WordPress must be able to use the new file as it could use the old one.
    async fn set_owner(
        &self,
        spot: &Spot,
        temporary: &Temporary,
        created: &FileAttributes,
    ) -> Result<()> {
        if created.uid == Some(0) {
            return Err(is_root());
        }
        let Some(old) = &spot.about else {
            return Ok(());
        };
        let differs = |old: Option<u32>, new: Option<u32>| old.is_some() && old != new;
        if differs(old.uid, created.uid) {
            return Err(WpKeepError::harmless(
                ErrorCode::PermissionDenied,
                "This file belongs to another account on the server. If WPKeep replaced it, your site might no longer be able to change it.",
            ));
        }
        if !differs(old.gid, created.gid) {
            return Ok(());
        }
        let owner = FileAttributes {
            uid: created.uid,
            gid: old.gid,
            ..FileAttributes::empty()
        };
        self.set(temporary, owner).await?;
        let now = self
            .files
            .look(&temporary.place)
            .await?
            .ok_or_else(is_changed)?;
        let rights = spot.rights().unwrap_or(0);
        // Another group is harmless if it may do the same as everybody.
        if differs(old.gid, now.gid) && (rights >> 3) & 7 != rights & 7 {
            return Err(WpKeepError::harmless(
                ErrorCode::PermissionDenied,
                "This file belongs to a group that this account isn't in. If WPKeep replaced it, your site might no longer be able to read it.",
            ));
        }
        Ok(())
    }

    /// The rights of the old file. A new one gets `rights`, or else what its
    /// folder suggests.
    async fn set_rights(
        &self,
        spot: &Spot,
        temporary: &Temporary,
        rights: Option<u32>,
    ) -> Result<()> {
        let wanted = match (&spot.about, rights) {
            (Some(_), _) => spot.rights(),
            (None, Some(rights)) => Some(rights & RIGHTS),
            (None, None) => {
                let folder = self.files.look(&spot.folder).await?;
                let rights = folder.and_then(|about| about.permissions);
                // Never open to changes by everybody.
                rights.map(|rights| (rights & 0o664) | 0o600)
            }
        };
        let wanted = wanted.unwrap_or(0o644);
        let rights = FileAttributes {
            permissions: Some(wanted),
            ..FileAttributes::empty()
        };
        self.set(temporary, rights).await?;
        let now = self
            .files
            .look(&temporary.place)
            .await?
            .ok_or_else(is_changed)?;
        if now
            .permissions
            .is_some_and(|now| (now ^ wanted) & RIGHTS != 0)
        {
            return Err(WpKeepError::harmless(
                ErrorCode::PermissionDenied,
                "The server doesn't let WPKeep set the rights of the new file, so your site might not be able to read it.",
            ));
        }
        Ok(())
    }

    /// The caller checks what came of it, because some servers refuse and
    /// others only pretend.
    async fn set(&self, temporary: &Temporary, about: FileAttributes) -> Result<()> {
        match self
            .files
            .session
            .setstat(temporary.place.clone(), about)
            .await
        {
            Err(error) if !is_answer(&error) => Err(changing_error(&error)),
            _ => Ok(()),
        }
    }

    /// The only step in which the site itself changes.
    async fn switch(&self, spot: &Spot, temporary: &Temporary) -> Result<()> {
        let session = &self.files.session;
        let (from, to) = (temporary.place.clone(), spot.place.clone());
        if spot.about.is_none() {
            return self.rename(&from, &to).await;
        }
        if session.can_switch {
            match session.posix_rename(from, to).await {
                Ok(_) => return Ok(()),
                Err(Error::Status(status)) if status.status_code == StatusCode::OpUnsupported => {}
                Err(error) => return Err(may_have_changed(&error)),
            }
        }
        self.switch_slowly(spot, temporary).await
    }

    /// For a server that can't put a file in the place of another. For a
    /// moment there is none.
    async fn switch_slowly(&self, spot: &Spot, temporary: &Temporary) -> Result<()> {
        let aside = self.temporary(spot, Some(&spot.path)).await?;
        if let Err(error) = self.rename(&spot.place, &aside.place).await {
            if error.effect == Effect::None {
                let _ = self.history.settle(&aside.path).await;
            }
            return Err(error);
        }
        if let Err(mut error) = self.rename(&temporary.place, &spot.place).await {
            if error.effect == Effect::None {
                if self.rename(&aside.place, &spot.place).await.is_ok() {
                    let _ = self.history.settle(&aside.path).await;
                } else {
                    error.effect = Effect::Unknown;
                }
            }
            return Err(error);
        }
        self.remove_temporary(&aside).await;
        Ok(())
    }

    /// Never replaces anything.
    async fn rename(&self, from: &SftpString, to: &SftpString) -> Result<()> {
        // Most servers refuse to replace a file here, but not all.
        if self.files.look(to).await?.is_some() {
            return Err(is_taken());
        }
        let session = &self.files.session;
        match session.rename(from.clone(), to.clone()).await {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = may_have_changed(&error);
                if error.effect == Effect::None && self.files.look(to).await?.is_some() {
                    return Err(is_taken());
                }
                Err(error)
            }
        }
    }

    pub async fn make_folder(&self, path: &str) -> Result<()> {
        let prepare = async {
            self.tidy().await?;
            self.spot(path).await
        };
        let spot = self.context.limit(Effect::None, prepare).await?;
        if spot.about.is_some() {
            return Err(is_taken());
        }
        let session = &self.files.session;
        match session.mkdir(spot.place, FileAttributes::empty()).await {
            Ok(_) => Ok(()),
            Err(error) => Err(may_have_changed(&error)),
        }
    }

    pub async fn move_to(&self, from: &str, to: &str) -> Result<()> {
        let prepare = async {
            self.tidy().await?;
            let from = self.spot(from).await?;
            if from.about.is_none() {
                return Err(is_gone());
            }
            let to = self.spot(to).await?;
            // A link can hide this from the check of the paths.
            let is_inside = to
                .place
                .strip_prefix(from.place.as_bytes())
                .is_some_and(|rest| rest.starts_with(b"/"));
            if is_inside {
                return Err(WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "A folder can't move into itself.",
                ));
            }
            Ok((from, to))
        };
        let (from, to) = self.context.limit(Effect::None, prepare).await?;
        self.rename(&from.place, &to.place).await
    }

    pub async fn delete(&self, path: &str, without_copy: bool) -> Result<Option<OldFilesId>> {
        let mut trail = Trail::default();
        let prepare = async {
            self.tidy().await?;
            let spot = self.spot(path).await?;
            if spot.about.is_none() {
                return Err(is_gone());
            }
            self.context.step("Looking at what will be deleted.");
            let (doomed, bytes) = walk(&self.files, &spot.place, spot.about.as_ref()).await?;
            if !without_copy {
                if bytes > LARGEST_COPY {
                    return Err(is_too_large_to_keep());
                }
                trail.old = Some(self.keep_deleted(&spot, &doomed, bytes).await?);
            }
            self.check_folder(&spot).await?;
            Ok(doomed)
        };
        let outcome = match self.context.limit(Effect::None, prepare).await {
            Ok(doomed) => remove_all(&self.files, &self.context, doomed).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(()) => Ok(trail.old),
            Err(error) => {
                if error.effect == Effect::None {
                    self.undo(trail).await;
                }
                Err(error)
            }
        }
    }

    async fn keep_deleted(&self, spot: &Spot, doomed: &[Doomed], bytes: u64) -> Result<OldFilesId> {
        let about = OldFiles {
            path: spot.path.clone(),
            change: FileChange::Deleted,
        };
        let copy = self.history.begin(about, bytes).await?;
        let mut done = 0;
        for one in doomed {
            let kind = match one.kind {
                FileKind::File => OldKind::File,
                FileKind::Folder => OldKind::Folder,
                FileKind::Link => {
                    let answer = self.files.session.readlink(one.place.clone()).await;
                    let files = answer.map_err(|error| reading_error(&error))?.files;
                    let target = files.into_iter().next();
                    OldKind::Link {
                        target: target.map_or_else(Vec::new, |file| file.filename.to_vec()),
                    }
                }
                // There is nothing in a socket to keep.
                FileKind::Other => continue,
            };
            let is_file = kind == OldKind::File;
            copy.begin(OldEntry {
                path: one.path.clone(),
                kind,
                rights: one.rights,
            })
            .await?;
            if is_file {
                match self.copy(&one.place, copy.as_ref()).await {
                    Ok((_, bytes)) => done += bytes,
                    Err(error) if error.code == ErrorCode::PermissionDenied => {
                        return Err(WpKeepError::harmless(
                            ErrorCode::ConfirmationRequired,
                            "This account can't read all of it, so WPKeep can't keep a copy. Confirm that you want to delete it without one.",
                        ));
                    }
                    Err(error) => return Err(error),
                }
                self.context.report(Progress {
                    phase: "Keeping a copy on this computer".to_owned(),
                    done: Some(done),
                    total: Some(bytes),
                });
            }
        }
        copy.keep().await
    }

    /// Finds a place without following a link at its end.
    async fn spot(&self, path: &str) -> Result<Spot> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = self.files.follow(folder).await?;
        self.spot_in(folder, name.as_bytes()).await
    }

    /// Like [`Self::spot`], for a real path that the server gave.
    async fn spot_of(&self, real: &SftpString) -> Result<Spot> {
        let at = real.iter().rposition(|byte| *byte == b'/');
        // The site's folder itself is never changed.
        let at = at
            .filter(|_| *real != self.files.root)
            .ok_or_else(outside)?;
        let folder = SftpString::from(&real[..at.max(1)]);
        self.spot_in(folder, &real[at + 1..]).await
    }

    async fn spot_in(&self, folder: SftpString, name: &[u8]) -> Result<Spot> {
        let place = folder.join(name);
        let below = self.files.below_root(&place).ok_or_else(outside)?;
        let below = below.strip_prefix(b"/").unwrap_or(below);
        let path = String::from_utf8(below.to_vec()).map_err(|_| {
            WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "The name of this folder isn't text, so WPKeep can't change what is in it.",
            )
        })?;
        Ok(Spot {
            about: self.files.look(&place).await?,
            folder,
            place,
            path,
        })
    }

    /// Whether the folder is still where it was, and no link by now.
    async fn check_folder(&self, spot: &Spot) -> Result<()> {
        self.files.check_real(&spot.folder).await
    }

    /// Makes up a name next to `spot` and notes it, so that WPKeep can clean up
    /// after a lost connection. Nothing is created yet.
    async fn temporary(&self, spot: &Spot, belongs_at: Option<&str>) -> Result<Temporary> {
        let name = temporary_name(&spot.path);
        let folder = spot.path.rsplit_once('/').map(|(folder, _)| folder);
        let path = folder.map_or_else(|| name.clone(), |folder| format!("{folder}/{name}"));
        self.in_use
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.clone());
        let temporary = Temporary {
            place: spot.folder.join(&name),
            path: path.clone(),
            _in_use: Arc::new(UsedName {
                name: path.clone(),
                in_use: self.in_use.clone(),
            }),
        };
        self.history
            .note(UnfinishedFile {
                temporary: path,
                belongs_at: belongs_at.map(str::to_owned),
            })
            .await?;
        Ok(temporary)
    }

    /// Leaves everything as it was before the change.
    async fn undo(&self, trail: Trail) {
        if let Some(temporary) = &trail.temporary {
            self.remove_temporary(temporary).await;
        }
        if let Some(old) = trail.old {
            let _ = self.history.forget(old).await;
        }
    }

    /// If this fails, the note stays and the next change tries again.
    async fn remove_temporary(&self, temporary: &Temporary) {
        let remove = async {
            let about = self.files.look(&temporary.place).await?;
            self.remove_unfinished(&temporary.place, about.as_ref())
                .await
        };
        if let Ok(Ok(())) = tokio::time::timeout(TIDY_LIMIT, remove).await {
            let _ = self.history.settle(&temporary.path).await;
        }
    }

    /// `about` says what has the temporary name, if anything does.
    async fn remove_unfinished(
        &self,
        place: &SftpString,
        about: Option<&FileAttributes>,
    ) -> Result<()> {
        match about.map(kind) {
            None => Ok(()),
            Some(FileKind::Folder) => {
                let private = FileAttributes {
                    permissions: Some(0o700),
                    ..FileAttributes::empty()
                };
                // It can already have rights that keep it from being emptied.
                let _ = self.files.session.setstat(place.clone(), private).await;
                let (all, _) = walk(&self.files, place, about).await?;
                // The user may have cancelled, and this still has to go.
                let context = RunContext {
                    cancel: Default::default(),
                    ..self.context.clone()
                };
                remove_all(&self.files, &context, all).await
            }
            Some(_) => match self.files.session.remove(place.clone()).await {
                Err(error) if !is_missing(&error) => Err(changing_error(&error)),
                _ => Ok(()),
            },
        }
    }

    /// Cleans up what an earlier change left when its connection was cut. An
    /// old file that was moved aside goes back if its place is empty.
    async fn tidy(&self) -> Result<()> {
        for left in self.history.unfinished().await? {
            let runs = self
                .in_use
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&left.temporary);
            if runs {
                continue;
            }
            match self.tidy_one(&left).await {
                Ok(()) => self.history.settle(&left.temporary).await?,
                Err(error) if error.code == ErrorCode::ConnectionLost => return Err(error),
                // It must not stand in the way of other files.
                Err(error) => {
                    tracing::warn!(code = ?error.code, "a temporary file could not be removed");
                }
            }
        }
        Ok(())
    }

    async fn tidy_one(&self, left: &UnfinishedFile) -> Result<()> {
        let folder = left.temporary.rsplit_once('/').map_or("", |parts| parts.0);
        match self.files.locate(folder).await {
            Err(error) if is_missing(&error) => return Ok(()),
            _ => {}
        }
        let spot = self.spot(&left.temporary).await?;
        if spot.about.is_none() {
            return Ok(());
        }
        if let Some(home) = &left.belongs_at {
            let home = self.spot(home).await?;
            if home.about.is_none() {
                return self.rename(&spot.place, &home.place).await;
            }
        }
        self.remove_unfinished(&spot.place, spot.about.as_ref())
            .await
    }
}

impl Spot {
    fn kind(&self) -> Option<FileKind> {
        self.about.as_ref().map(kind)
    }

    fn size(&self) -> u64 {
        self.about.as_ref().map_or(0, size)
    }

    fn rights(&self) -> Option<u32> {
        self.about.as_ref().and_then(rights)
    }
}

/// Nobody can guess it. It keeps the ending, so that a web server never shows
/// the code of an unfinished PHP file.
fn temporary_name(path: &str) -> String {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let random = Uuid::new_v4().simple();
    // WordPress runs every PHP file in this folder, also an unfinished one.
    let runs_everything = folder.rsplit('/').next() == Some("mu-plugins");
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    match ending {
        Some(ending) if !runs_everything && ending.len() <= 16 => {
            format!("{START_OF_TEMPORARY}{random}.{ending}")
        }
        _ => format!("{START_OF_TEMPORARY}{random}.part"),
    }
}

fn is_taken() -> WpKeepError {
    changed("There is already something with this name.")
}

fn is_gone() -> WpKeepError {
    changed("This file or folder isn't there any more.")
}

fn is_changed() -> WpKeepError {
    changed("Someone else changed this file meanwhile. Nothing was replaced.")
}

fn is_not_whole() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::FilesystemError,
        "The file didn't arrive whole. The server's disk may be full.",
    )
}

fn is_too_large_to_keep() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::ConfirmationRequired,
        "This is larger than 200 MB, so WPKeep won't keep a copy. Confirm that you want to go on without one.",
    )
}

pub fn is_root() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::PermissionDenied,
        "This connection logs in as root, so WPKeep only looks and downloads. Use the site's own account to change files.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unfinished_file_is_never_shown_or_run() {
        let ending = |path| temporary_name(path).rsplit_once('.').unwrap().1.to_owned();
        assert_eq!(ending("index.php"), "php");
        assert_eq!(ending("wp-content/photo.jpg"), "jpg");
        assert_eq!(ending("wp-content/mu-plugins/tool.php"), "part");
        assert_eq!(ending("wp-content/mu-plugins/tool/tool.php"), "php");
        assert_eq!(ending("LICENSE"), "part");
        assert_ne!(temporary_name("a"), temporary_name("a"));
    }
}
