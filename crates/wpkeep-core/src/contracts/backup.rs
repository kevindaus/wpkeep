use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::Result;

/// One stream of a site's backup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BackupPart {
    /// SQL that creates and fills every table.
    Database,
    /// A tar archive.
    Files {
        /// Where its files belong, such as `wp-content`. Empty for the site's
        /// own folder.
        folder: String,
    },
}

/// Receives a backup while it arrives, so that no copy is made on the server.
///
/// The order is [`Self::expect`] once, then for each part [`Self::begin`],
/// [`Self::write`] any number of times and [`Self::end`]. Whoever started the
/// backup decides whether it is complete. After an error it never is.
#[async_trait]
pub trait BackupSink: Send + Sync {
    /// Says how much will come, if that is known. Fails if there is no room.
    async fn expect(&self, bytes: Option<u64>) -> Result<()>;
    async fn begin(&self, part: BackupPart) -> Result<()>;
    async fn write(&self, data: Vec<u8>) -> Result<()>;
    async fn end(&self) -> Result<()>;
}

/// Gives a backup back, one part after the other, so that it can be restored.
#[async_trait]
pub trait BackupSource: Send + Sync {
    /// The next part. Nothing once all of them came and the whole backup was
    /// intact. What is left of the part before is skipped.
    async fn next(&self) -> Result<Option<BackupPart>>;
    /// More of the current part, or nothing at its end.
    async fn read(&self) -> Result<Option<Vec<u8>>>;
}
