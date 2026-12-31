//! Keeps what WPKeep replaced or deleted on each site, for some time.

use std::{
    fs, io,
    io::ErrorKind,
    path::PathBuf,
    str::FromStr,
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use rusqlite::params;
use time::{Duration, OffsetDateTime};
use wpkeep_core::contracts::{
    ErrorCode, FileChange, FileHistory, OldEntry, OldFiles, OldFilesCopy, OldFilesId,
    OldFilesReader, OldFilesWriter, Result, SiteId, UnfinishedFile, WpKeepError,
};

use crate::{
    Database, EncryptedCredentials,
    backup_sink::{LEAVE_FREE, free_space},
    database::StorageError,
    old_file::{OldFileReader, OldFileWriter, Piece},
    values::{from_time, from_word, time, word},
};

const KEPT_FOR: Duration = Duration::days(30);
/// Marks a copy that isn't complete.
const PART: &str = "part";

/// The old files of every site.
#[derive(Clone)]
pub struct OldFilesStore {
    folder: PathBuf,
    database: Database,
    credentials: Arc<EncryptedCredentials>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldFilesRecord {
    pub id: OldFilesId,
    pub path: String,
    pub change: FileChange,
    pub kept_at: OffsetDateTime,
    pub entries: u32,
    pub size: u64,
}

impl OldFilesStore {
    /// Removes what a sudden end of the app left, and what is too old.
    pub async fn open(
        folder: PathBuf,
        database: Database,
        credentials: Arc<EncryptedCredentials>,
    ) -> Self {
        let store = Self {
            folder,
            database,
            credentials,
        };
        for file in store.files() {
            if file.extension().is_some_and(|ending| ending == PART) {
                let _ = fs::remove_file(file);
            }
        }
        store.remove_old().await;
        store
    }

    #[must_use]
    pub fn of(&self, site: SiteId) -> Arc<dyn FileHistory> {
        Arc::new(SiteHistory {
            store: self.clone(),
            site,
        })
    }

    /// The newest first.
    pub async fn list(&self, site: SiteId) -> Result<Vec<OldFilesRecord>> {
        self.database
            .with(move |sql| {
                let mut statement = sql.prepare(
                    "SELECT id, path, change, kept_at, entries, size FROM old_files
                     WHERE site_id = ?1 ORDER BY kept_at DESC, rowid DESC",
                )?;
                let mut rows = statement.query([site.to_string()])?;
                let mut found = Vec::new();
                while let Some(row) = rows.next()? {
                    found.push(OldFilesRecord {
                        id: from_word(row.get(0)?)?,
                        path: row.get(1)?,
                        change: from_word(row.get(2)?)?,
                        kept_at: from_time(row.get(3)?)?,
                        entries: row.get(4)?,
                        size: u64::try_from(row.get::<_, i64>(5)?)
                            .map_err(|_| StorageError::Format)?,
                    });
                }
                Ok(found)
            })
            .await
    }

    /// Fails if the site has no such copy.
    pub async fn content(&self, site: SiteId, id: OldFilesId) -> Result<OldFilesContent> {
        self.content_of(site, id).await.map(|(_, content)| content)
    }

    async fn content_of(
        &self,
        site: SiteId,
        id: OldFilesId,
    ) -> Result<(OldFilesRecord, OldFilesContent)> {
        let mut known = self.list(site).await?.into_iter();
        let record = known.find(|record| record.id == id);
        let record = record.ok_or_else(unreadable)?;
        let key = self.credentials.vault_key(site).await?;
        let path = self.file(id);
        let reader = blocking(move || OldFileReader::open(&path, key, context(site, id)))
            .await
            .map_err(|_| unreadable())?;
        let content = OldFilesContent {
            reader: Arc::new(Mutex::new(reader)),
            next: tokio::sync::Mutex::default(),
        };
        Ok((record, content))
    }

    /// Removes copies after 30 days, and those of sites that are gone. Call it
    /// now and then.
    pub async fn remove_old(&self) {
        let before = OffsetDateTime::now_utc() - KEPT_FOR;
        self.remove_before(before).await;
    }

    async fn remove_before(&self, before: OffsetDateTime) {
        // Looked at first, because a copy that is kept meanwhile must stay.
        let files = self.files();
        let known = self.database.with(move |sql| {
            sql.execute("DELETE FROM old_files WHERE kept_at < ?1", [time(before)?])?;
            let mut statement = sql.prepare("SELECT id FROM old_files")?;
            let mut rows = statement.query([])?;
            let mut known = Vec::<OldFilesId>::new();
            while let Some(row) = rows.next()? {
                known.push(from_word(row.get(0)?)?);
            }
            Ok(known)
        });
        let Ok(known) = known.await else {
            return;
        };
        for file in files {
            let name = file.file_name().and_then(|name| name.to_str());
            // Anything else in the folder isn't WPKeep's.
            let id = name.and_then(|name| OldFilesId::from_str(name).ok());
            if id.is_some_and(|id| !known.contains(&id)) {
                let _ = fs::remove_file(file);
            }
        }
    }

    fn files(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten();
        entries.flatten().map(|entry| entry.path()).collect()
    }

    fn file(&self, id: OldFilesId) -> PathBuf {
        self.folder.join(id.to_string())
    }
}

/// Reads a copy from its start.
pub struct OldFilesContent {
    reader: Arc<Mutex<OldFileReader>>,
    /// Came at the end of a file, and starts the next one.
    next: tokio::sync::Mutex<Option<Piece>>,
}

#[async_trait]
impl OldFilesReader for OldFilesContent {
    async fn next(&self) -> Result<Option<OldEntry>> {
        let mut next = self.next.lock().await;
        loop {
            let piece = match next.take() {
                Some(piece) => piece,
                None => self.piece().await?,
            };
            match piece {
                Piece::Entry(entry) => return Ok(Some(entry)),
                Piece::Data(_) => {}
                Piece::End => {
                    *next = Some(Piece::End);
                    return Ok(None);
                }
            }
        }
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let mut next = self.next.lock().await;
        if next.is_some() {
            return Ok(None);
        }
        match self.piece().await? {
            Piece::Data(data) => Ok(Some(data)),
            other => {
                *next = Some(other);
                Ok(None)
            }
        }
    }
}

impl OldFilesContent {
    async fn piece(&self) -> Result<Piece> {
        let reader = self.reader.clone();
        blocking(move || reader.lock().unwrap_or_else(PoisonError::into_inner).next())
            .await
            .map_err(|_| unreadable())
    }
}

struct SiteHistory {
    store: OldFilesStore,
    site: SiteId,
}

#[async_trait]
impl FileHistory for SiteHistory {
    async fn begin(&self, about: OldFiles, bytes: u64) -> Result<Box<dyn OldFilesWriter>> {
        let key = self.store.credentials.key_or_new(self.site).await?;
        let id = OldFilesId::random();
        let (site, folder) = (self.site, self.store.folder.clone());
        let part = self.store.file(id).with_extension(PART);
        let target = part.clone();
        let file = blocking(move || {
            fs::create_dir_all(&folder)?;
            let needed = bytes.saturating_add(LEAVE_FREE);
            if free_space(&folder).is_some_and(|room| room < needed) {
                return Err(ErrorKind::StorageFull.into());
            }
            OldFileWriter::create(&target, key, context(site, id))
        });
        Ok(Box::new(Copy {
            file: Arc::new(Mutex::new(Some(
                file.await.map_err(|error| failed(&error))?,
            ))),
            part: Part(part),
            store: self.store.clone(),
            site,
            id,
            about,
        }))
    }

    async fn open(&self, old: OldFilesId) -> Result<OldFilesCopy> {
        let (record, content) = self.store.content_of(self.site, old).await?;
        Ok(OldFilesCopy {
            about: OldFiles {
                path: record.path,
                change: record.change,
            },
            size: record.size,
            reader: Box::new(content),
        })
    }

    async fn forget(&self, old: OldFilesId) -> Result<()> {
        let site = self.site;
        self.store
            .database
            .with(move |sql| {
                sql.execute(
                    "DELETE FROM old_files WHERE site_id = ?1 AND id = ?2",
                    [site.to_string(), old.to_string()],
                )?;
                Ok(())
            })
            .await?;
        // If this fails, it goes at the next start.
        let _ = fs::remove_file(self.store.file(old));
        Ok(())
    }

    async fn note(&self, unfinished: UnfinishedFile) -> Result<()> {
        let site = self.site;
        self.store
            .database
            .with(move |sql| {
                sql.execute(
                    "INSERT INTO unfinished_files (site_id, temporary, belongs_at)
                     VALUES (?1, ?2, ?3)",
                    params![
                        site.to_string(),
                        unfinished.temporary,
                        unfinished.belongs_at
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn settle(&self, temporary: &str) -> Result<()> {
        let (site, temporary) = (self.site, temporary.to_owned());
        self.store
            .database
            .with(move |sql| {
                sql.execute(
                    "DELETE FROM unfinished_files WHERE site_id = ?1 AND temporary = ?2",
                    [site.to_string(), temporary],
                )?;
                Ok(())
            })
            .await
    }

    async fn unfinished(&self) -> Result<Vec<UnfinishedFile>> {
        let site = self.site;
        self.store
            .database
            .with(move |sql| {
                let mut statement = sql.prepare(
                    "SELECT temporary, belongs_at FROM unfinished_files WHERE site_id = ?1",
                )?;
                let rows = statement.query_map([site.to_string()], |row| {
                    Ok(UnfinishedFile {
                        temporary: row.get(0)?,
                        belongs_at: row.get(1)?,
                    })
                })?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .await
    }
}

/// Removes an incomplete copy when it is dropped.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        // Gone already once the copy is complete.
        let _ = fs::remove_file(&self.0);
    }
}

struct Copy {
    // Closed before the file goes, because Windows can't delete an open one.
    file: Arc<Mutex<Option<OldFileWriter>>>,
    part: Part,
    store: OldFilesStore,
    site: SiteId,
    id: OldFilesId,
    about: OldFiles,
}

impl Copy {
    async fn with(
        &self,
        work: impl FnOnce(&mut OldFileWriter) -> io::Result<()> + Send + 'static,
    ) -> Result<()> {
        let file = self.file.clone();
        blocking(move || {
            let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
            file.as_mut().map_or(Err(ErrorKind::Other.into()), work)
        })
        .await
        .map_err(|error| failed(&error))
    }
}

#[async_trait]
impl OldFilesWriter for Copy {
    async fn begin(&self, entry: OldEntry) -> Result<()> {
        self.with(move |file| file.begin(&entry)).await
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.with(move |file| file.write(&data)).await
    }

    async fn keep(self: Box<Self>) -> Result<OldFilesId> {
        let file = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let file = file.ok_or_else(|| failed(&ErrorKind::Other.into()))?;
        let (entries, size) = (file.entries, file.size);
        blocking(move || file.finish())
            .await
            .map_err(|error| failed(&error))?;
        let (site, id) = (self.site, self.id);
        let OldFiles { path, change } = self.about.clone();
        // The row comes first, because a complete file without one is removed.
        self.store
            .database
            .with(move |sql| {
                sql.execute(
                    "INSERT INTO old_files (id, site_id, path, change, kept_at, entries, size)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        id.to_string(),
                        site.to_string(),
                        path,
                        word(&change)?,
                        time(OffsetDateTime::now_utc())?,
                        entries,
                        i64::try_from(size).map_err(|_| StorageError::Format)?,
                    ],
                )?;
                Ok(())
            })
            .await?;
        if let Err(error) = fs::rename(&self.part.0, self.store.file(id)) {
            let _ = self.store.of(site).forget(id).await;
            return Err(failed(&error));
        }
        Ok(id)
    }
}

fn context(site: SiteId, id: OldFilesId) -> String {
    format!("{site}\n{id}")
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(ErrorKind::Other.into()))
}

fn failed(error: &io::Error) -> WpKeepError {
    tracing::error!(kind = ?error.kind(), "could not keep an old file");
    let message = if error.kind() == ErrorKind::StorageFull {
        "This computer has no room for a copy of the old version, so nothing was changed."
    } else {
        "WPKeep couldn't keep a copy of the old version, so nothing was changed."
    };
    WpKeepError::harmless(ErrorCode::StorageFailed, message)
}

fn unreadable() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep can't read this old version any more.",
    )
}

#[cfg(test)]
mod tests {
    use wpkeep_core::contracts::{Environment, OldKind, Site, SitePolicy, SiteStore};
    use wpkeep_testkit::{FakeVault, SECRET_MARKER};

    use super::*;

    fn entry(path: &str, kind: OldKind) -> OldEntry {
        OldEntry {
            path: path.into(),
            kind,
            rights: Some(0o640),
        }
    }

    fn about(path: &str) -> OldFiles {
        OldFiles {
            path: path.to_owned(),
            change: FileChange::Deleted,
        }
    }

    async fn store(folder: &std::path::Path) -> (OldFilesStore, SiteId) {
        let database = Database::in_memory().unwrap();
        let site = Site {
            id: SiteId::random(),
            name: "Bakery".to_owned(),
            url: "https://example.com".to_owned(),
            environment: Environment::Production,
            linked_site: None,
            category: None,
            tags: Vec::new(),
            identity: None,
            adapter_order: Vec::new(),
            policy: SitePolicy::default_for(Environment::Production),
            paused: false,
        };
        database.save_site(&site).await.unwrap();
        let vault = Arc::new(FakeVault::default());
        let credentials = Arc::new(EncryptedCredentials::new(database.clone(), vault));
        let folder = folder.join("old-files");
        (
            OldFilesStore::open(folder, database, credentials).await,
            site.id,
        )
    }

    #[tokio::test]
    async fn a_deleted_folder_comes_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let (store, site) = store(folder.path()).await;
        let long: Vec<u8> = (0..700_000_u32).map(|n| (n % 251) as u8).collect();
        let link = OldKind::Link {
            target: b"caf\xe9".to_vec(),
        };

        let copy = store.of(site).begin(about("old"), 1).await.unwrap();
        copy.begin(entry("", OldKind::Folder)).await.unwrap();
        copy.begin(entry("a.php", OldKind::File)).await.unwrap();
        copy.write(SECRET_MARKER.into()).await.unwrap();
        copy.write(long.clone()).await.unwrap();
        copy.begin(entry("empty", OldKind::File)).await.unwrap();
        copy.begin(entry("link", link.clone())).await.unwrap();
        let id = copy.keep().await.unwrap();

        let known = store.list(site).await.unwrap();
        let size = (SECRET_MARKER.len() + long.len()) as u64;
        assert_eq!((known[0].id, known[0].entries), (id, 4));
        assert_eq!((known[0].size, known[0].path.as_str()), (size, "old"));
        let file = store.file(id);
        let bytes = fs::read(&file).unwrap();
        let has = |wanted: &[u8]| bytes.windows(wanted.len()).any(|part| part == wanted);
        assert!(!has(SECRET_MARKER.as_bytes()) && !has(b"a.php"));

        let content = store.content(site, id).await.unwrap();
        let next = async || content.next().await.unwrap();
        assert_eq!(next().await, Some(entry("", OldKind::Folder)));
        assert_eq!(content.read().await.unwrap(), None);
        assert_eq!(next().await, Some(entry("a.php", OldKind::File)));
        let mut read = Vec::new();
        while let Some(data) = content.read().await.unwrap() {
            read.extend(data);
        }
        assert_eq!(read, [SECRET_MARKER.as_bytes(), &long].concat());
        assert_eq!(next().await, Some(entry("empty", OldKind::File)));
        assert_eq!(content.read().await.unwrap(), None);
        assert_eq!(next().await, Some(entry("link", link)));
        assert_eq!(next().await, None);
        assert_eq!(next().await, None);

        // A damaged copy never ends like a whole one.
        for damaged in [&bytes[..bytes.len() - 1], &bytes[..bytes.len() - 45]] {
            fs::write(&file, damaged).unwrap();
            let content = store.content(site, id).await.unwrap();
            while let Ok(entry) = content.next().await {
                assert!(entry.is_some());
            }
        }
        assert!(store.content(SiteId::random(), id).await.is_err());
    }

    #[tokio::test]
    async fn only_wanted_copies_stay() {
        let folder = tempfile::tempdir().unwrap();
        let (store, site) = store(folder.path()).await;
        let history = store.of(site);
        let copy = async |path| {
            let copy = history.begin(about(path), 1).await.unwrap();
            copy.begin(entry("", OldKind::File)).await.unwrap();
            copy
        };
        drop(copy("cut").await);
        assert!(store.files().is_empty());
        let unwanted = copy("unwanted").await.keep().await.unwrap();
        history.forget(unwanted).await.unwrap();
        assert!(store.files().is_empty());

        copy("kept").await.keep().await.unwrap();
        fs::write(store.folder.join("notes.txt"), "not WPKeep's").unwrap();
        fs::write(store.file(OldFilesId::random()), "lost").unwrap();
        store.remove_old().await;
        assert_eq!(store.files().len(), 2);
        assert_eq!(store.list(site).await.unwrap()[0].path, "kept");
        store.remove_before(OffsetDateTime::now_utc()).await;
        assert_eq!(store.files().len(), 1);
        assert!(store.list(site).await.unwrap().is_empty());

        let error = history.begin(about("huge"), u64::MAX).await.err().unwrap();
        assert_eq!(error.code, ErrorCode::StorageFailed);
    }

    #[tokio::test]
    async fn an_unfinished_change_is_remembered_for_its_site() {
        let folder = tempfile::tempdir().unwrap();
        let (store, site) = store(folder.path()).await;
        let history = store.of(site);
        let left = UnfinishedFile {
            temporary: "a/.wpkeep-1.php".to_owned(),
            belongs_at: Some("a/index.php".to_owned()),
        };
        history.note(left.clone()).await.unwrap();
        assert_eq!(
            history.unfinished().await.unwrap(),
            std::slice::from_ref(&left)
        );
        let other = store.of(SiteId::random());
        assert!(other.unfinished().await.unwrap().is_empty());
        history.settle(&left.temporary).await.unwrap();
        assert!(history.unfinished().await.unwrap().is_empty());
    }
}
