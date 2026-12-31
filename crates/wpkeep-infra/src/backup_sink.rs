//! Writes a backup to this computer while it arrives.

use std::{
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use tokio::{
    sync::{Mutex, mpsc},
    task::JoinHandle,
};
use wpkeep_core::contracts::{BackupPart, BackupSink, ErrorCode, Result, WpKeepError};

use crate::{
    RecoveryCode,
    backup_file::{BackupAbout, BackupWriter},
};

/// WPKeep never fills the disk up to here, because the computer needs some
/// room for itself.
pub(crate) const LEAVE_FREE: u64 = 512 * 1024 * 1024;
const LOOK_AGAIN_AFTER: u64 = 64 * 1024 * 1024;
/// Enough to keep the disk busy, and little enough for memory.
const WAITING_PIECES: usize = 32;

enum Order {
    Begin(BackupPart),
    Write(Vec<u8>),
    End,
    Finish,
}

/// A backup file that is being written, in a thread of its own.
pub struct BackupFile {
    path: PathBuf,
    orders: Mutex<Option<mpsc::Sender<Order>>>,
    writer: Mutex<Option<JoinHandle<io::Result<u64>>>>,
    has_begun: AtomicBool,
}

impl BackupFile {
    /// Creates the file and the folders above it.
    pub async fn create(path: PathBuf, code: RecoveryCode, about: BackupAbout) -> Result<Self> {
        let target = path.clone();
        let mut file = tokio::task::spawn_blocking(move || {
            if let Some(folder) = target.parent() {
                std::fs::create_dir_all(folder)?;
            }
            BackupWriter::create(&target, &code, &about)
        })
        .await
        .map_err(|_| write_failed(&ErrorKind::Other.into()))?
        .map_err(|error| write_failed(&error))?;

        let (orders, mut waiting) = mpsc::channel(WAITING_PIECES);
        let target = path.clone();
        let writer = tokio::task::spawn_blocking(move || {
            let mut look_at = 0;
            while let Some(order) = waiting.blocking_recv() {
                match order {
                    Order::Begin(part) => file.begin(&part)?,
                    Order::Write(data) => file.write(&data)?,
                    Order::End => file.end()?,
                    Order::Finish => return file.finish(),
                }
                if file.size() >= look_at {
                    look_at = file.size() + LOOK_AGAIN_AFTER;
                    if room_at(&target).is_some_and(|room| room < LEAVE_FREE) {
                        return Err(ErrorKind::StorageFull.into());
                    }
                }
            }
            Err(ErrorKind::Interrupted.into())
        });
        Ok(Self {
            path,
            orders: Mutex::new(Some(orders)),
            writer: Mutex::new(Some(writer)),
            has_begun: AtomicBool::new(false),
        })
    }

    /// Call this once every part has arrived. Answers the size of the file.
    pub async fn finish(&self) -> Result<u64> {
        self.order(Order::Finish).await?;
        self.outcome().await.map_err(|error| write_failed(&error))
    }

    /// Stops and removes the file.
    pub async fn discard(&self) {
        self.orders.lock().await.take();
        let _ = self.outcome().await;
        remove_file(&self.path);
    }

    async fn order(&self, order: Order) -> Result<()> {
        let orders = self.orders.lock().await.clone();
        let sent = match orders {
            Some(orders) => orders.send(order).await.is_ok(),
            None => false,
        };
        if sent {
            return Ok(());
        }
        let error = self.outcome().await.err();
        Err(write_failed(
            &error.unwrap_or_else(|| ErrorKind::Other.into()),
        ))
    }

    async fn outcome(&self) -> io::Result<u64> {
        match self.writer.lock().await.take() {
            Some(writer) => writer.await.map_err(io::Error::other)?,
            None => Err(ErrorKind::Other.into()),
        }
    }
}

#[async_trait]
impl BackupSink for BackupFile {
    async fn expect(&self, bytes: Option<u64>) -> Result<()> {
        // Another connection may try after the first one failed part-way. Its
        // parts must not end up behind the others.
        if self.has_begun.swap(true, Ordering::Relaxed) {
            return Err(WpKeepError::harmless(
                ErrorCode::ConnectionLost,
                "The connection was lost during the backup.",
            ));
        }
        let needed = bytes.unwrap_or(0).saturating_add(LEAVE_FREE);
        // It gets smaller by compressing, but nobody knows by how much.
        match room_at(&self.path) {
            Some(room) if room < needed => Err(no_room()),
            _ => Ok(()),
        }
    }

    async fn begin(&self, part: BackupPart) -> Result<()> {
        self.order(Order::Begin(part)).await
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.order(Order::Write(data)).await
    }

    async fn end(&self) -> Result<()> {
        self.order(Order::End).await
    }
}

fn room_at(file: &Path) -> Option<u64> {
    free_space(file.parent()?)
}

/// How much fits on the disk with this folder, which may not exist yet.
#[must_use]
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = folder.ancestors().find(|folder| folder.is_dir())?;
    fs4::available_space(folder).ok()
}

/// Removes a backup's file. One that is already gone is fine.
pub fn remove_backup_file(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            tracing::error!(kind = ?error.kind(), "could not remove a backup file");
            Err(WpKeepError::harmless(
                ErrorCode::StorageFailed,
                "WPKeep couldn't delete the backup file.",
            ))
        }
        _ => Ok(()),
    }
}

fn remove_file(path: &Path) {
    let _ = remove_backup_file(path);
}

fn no_room() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "This computer doesn't have enough free space for the backup.",
    )
}

pub(crate) fn write_failed(error: &io::Error) -> WpKeepError {
    if error.kind() == ErrorKind::StorageFull {
        return no_room();
    }
    tracing::error!(kind = ?error.kind(), "could not write a backup file");
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep couldn't write the backup file on this computer.",
    )
}
