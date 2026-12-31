use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    ErrorCode, FileHistory, OldEntry, OldFiles, OldFilesId, OldFilesWriter, Result, UnfinishedFile,
    WpKeepError,
};

/// Keeps old files in memory. Clones share them.
#[derive(Clone, Default)]
pub struct FakeHistory(Arc<Mutex<Kept>>);

#[derive(Default)]
struct Kept {
    copies: BTreeMap<OldFilesId, OldCopy>,
    unfinished: Vec<UnfinishedFile>,
    is_full: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldCopy {
    pub about: OldFiles,
    pub entries: Vec<(OldEntry, Vec<u8>)>,
}

impl FakeHistory {
    #[must_use]
    pub fn copies(&self) -> Vec<OldCopy> {
        self.with(|kept| kept.copies.values().cloned().collect())
    }

    #[must_use]
    pub fn copy(&self, id: OldFilesId) -> Option<OldCopy> {
        self.with(|kept| kept.copies.get(&id).cloned())
    }

    #[must_use]
    pub fn left(&self) -> Vec<UnfinishedFile> {
        self.with(|kept| kept.unfinished.clone())
    }

    /// Imitates a computer without room.
    pub fn fill_up(&self) {
        self.with(|kept| kept.is_full = true);
    }

    fn with<T>(&self, work: impl FnOnce(&mut Kept) -> T) -> T {
        work(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Writer {
    history: FakeHistory,
    copy: Mutex<OldCopy>,
}

#[async_trait]
impl FileHistory for FakeHistory {
    async fn begin(&self, about: OldFiles, _: u64) -> Result<Box<dyn OldFilesWriter>> {
        if self.with(|kept| kept.is_full) {
            return Err(WpKeepError::harmless(ErrorCode::StorageFailed, "No room."));
        }
        let entries = Vec::new();
        Ok(Box::new(Writer {
            history: self.clone(),
            copy: Mutex::new(OldCopy { about, entries }),
        }))
    }

    async fn forget(&self, old: OldFilesId) -> Result<()> {
        self.with(|kept| kept.copies.remove(&old));
        Ok(())
    }

    async fn note(&self, unfinished: UnfinishedFile) -> Result<()> {
        self.with(|kept| kept.unfinished.push(unfinished));
        Ok(())
    }

    async fn settle(&self, temporary: &str) -> Result<()> {
        self.with(|kept| kept.unfinished.retain(|left| left.temporary != temporary));
        Ok(())
    }

    async fn unfinished(&self) -> Result<Vec<UnfinishedFile>> {
        Ok(self.left())
    }
}

#[async_trait]
impl OldFilesWriter for Writer {
    async fn begin(&self, entry: OldEntry) -> Result<()> {
        let mut copy = self.copy.lock().unwrap_or_else(PoisonError::into_inner);
        copy.entries.push((entry, Vec::new()));
        Ok(())
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        let mut copy = self.copy.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, content)) = copy.entries.last_mut() {
            content.extend(data);
        }
        Ok(())
    }

    async fn keep(self: Box<Self>) -> Result<OldFilesId> {
        let id = OldFilesId::random();
        let copy = self
            .copy
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        self.history.with(|kept| kept.copies.insert(id, copy));
        Ok(id)
    }
}
