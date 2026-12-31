use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{OldFilesId, Result};

/// Receives a file while it arrives, so that a large one never has to fit in
/// memory. It is complete only once the operation has succeeded.
#[async_trait]
pub trait FileSink: Send + Sync {
    /// Says how much will come. Fails if there is no room.
    async fn expect(&self, bytes: u64) -> Result<()>;
    async fn write(&self, data: Vec<u8>) -> Result<()>;
}

/// Gives the file to upload, piece by piece.
#[async_trait]
pub trait FileSource: Send + Sync {
    fn size(&self) -> u64;
    /// More of the file, or nothing at its end.
    async fn read(&self) -> Result<Option<Vec<u8>>>;
}

/// Keeps what a change replaces or deletes, and remembers what a cut
/// connection left on the server. It belongs to one site.
///
/// Every path starts in the site's own folder.
#[async_trait]
pub trait FileHistory: Send + Sync {
    /// Starts a copy of about `bytes` bytes. Fails if there is no room.
    async fn begin(&self, about: OldFiles, bytes: u64) -> Result<Box<dyn OldFilesWriter>>;
    /// Opens a copy to put it back. Fails if the site has no such copy.
    async fn open(&self, old: OldFilesId) -> Result<OldFilesCopy>;
    /// Drops a copy, because nothing was changed in the end.
    async fn forget(&self, old: OldFilesId) -> Result<()>;
    /// Called before a file with a temporary name appears on the server.
    async fn note(&self, unfinished: UnfinishedFile) -> Result<()>;
    /// Called once the file with this temporary name is gone.
    async fn settle(&self, temporary: &str) -> Result<()>;
    async fn unfinished(&self) -> Result<Vec<UnfinishedFile>>;
}

/// Receives what is about to go. If it is dropped before [`Self::keep`],
/// nothing of it stays.
#[async_trait]
pub trait OldFilesWriter: Send + Sync {
    /// Begins the next file, folder or link.
    async fn begin(&self, entry: OldEntry) -> Result<()>;
    /// More of the current file.
    async fn write(&self, data: Vec<u8>) -> Result<()>;
    async fn keep(self: Box<Self>) -> Result<OldFilesId>;
}

/// Reads a copy from its start.
#[async_trait]
pub trait OldFilesReader: Send + Sync {
    /// The next file, folder or link. Nothing once all of them came and the
    /// whole copy was intact. What is left of a file before is skipped.
    async fn next(&self) -> Result<Option<OldEntry>>;
    /// More of the current file, or nothing at its end.
    async fn read(&self) -> Result<Option<Vec<u8>>>;
}

pub struct OldFilesCopy {
    pub about: OldFiles,
    /// All of its files together.
    pub size: u64,
    pub reader: Box<dyn OldFilesReader>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldFiles {
    pub path: String,
    pub change: FileChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FileChange {
    Replaced,
    Deleted,
}

/// One thing in a copy. A folder comes before what is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OldEntry {
    /// Below the path of the change, and empty for that path itself. Not
    /// always text, because old servers have names that aren't.
    pub path: Vec<u8>,
    pub kind: OldKind,
    pub rights: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OldKind {
    File,
    Folder,
    Link { target: Vec<u8> },
}

/// A file that has a temporary name while WPKeep changes something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnfinishedFile {
    pub temporary: String,
    /// Set for an old file that was moved aside. It goes back there if nothing
    /// took its place.
    pub belongs_at: Option<String>,
}
