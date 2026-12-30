use async_trait::async_trait;

use super::Result;

/// Receives a file while it arrives, so that a large one never has to fit in
/// memory. It is complete only once the operation has succeeded.
#[async_trait]
pub trait FileSink: Send + Sync {
    /// Says how much will come. Fails if there is no room.
    async fn expect(&self, bytes: u64) -> Result<()>;
    async fn write(&self, data: Vec<u8>) -> Result<()>;
}
