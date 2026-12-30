//! Reads a backup from this computer while it is being restored.

use std::{
    io::{self, ErrorKind, Read},
    path::Path,
};

use async_trait::async_trait;
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;
use wpkeep_core::contracts::{BackupPart, BackupSource, Result, WpKeepError};

use crate::{
    RecoveryCode,
    backup_export::{failed, open},
};

const PIECE: usize = 256 * 1024;
/// Enough to keep the connection busy, and little enough for memory.
const WAITING_PIECES: usize = 16;

enum Piece {
    Begin(BackupPart),
    Data(Vec<u8>),
    End,
    /// The whole file was there and unchanged.
    Whole,
}

/// The parts of a backup file, read in a thread of its own.
pub struct BackupContent {
    pieces: Mutex<mpsc::Receiver<Result<Piece>>>,
}

impl BackupContent {
    #[must_use]
    pub fn open(path: &Path, code: RecoveryCode) -> Self {
        let path = path.to_owned();
        let (pieces, waiting) = mpsc::channel(WAITING_PIECES);
        tokio::task::spawn_blocking(move || {
            let result = read_all(&path, &code, &pieces);
            // Nobody may be waiting any more.
            let _ = pieces.blocking_send(result.map(|()| Piece::Whole));
        });
        Self {
            pieces: Mutex::new(waiting),
        }
    }

    async fn piece(&self) -> Result<Piece> {
        let piece = self.pieces.lock().await.recv().await;
        piece.unwrap_or_else(|| Err(interrupted(&ErrorKind::Interrupted.into())))
    }
}

fn read_all(path: &Path, code: &RecoveryCode, pieces: &mpsc::Sender<Result<Piece>>) -> Result<()> {
    let send = |piece| {
        pieces
            .blocking_send(Ok(piece))
            .map_err(|_| io::Error::from(ErrorKind::Interrupted))
    };
    open(path, code)?
        .parts(|part, content| {
            send(Piece::Begin(part))?;
            loop {
                let mut data = Vec::with_capacity(PIECE);
                content.take(PIECE as u64).read_to_end(&mut data)?;
                if data.is_empty() {
                    return send(Piece::End);
                }
                send(Piece::Data(data))?;
            }
        })
        .map_err(|error| interrupted(&error))
}

fn interrupted(error: &io::Error) -> WpKeepError {
    failed(error, &CancellationToken::new())
}

#[async_trait]
impl BackupSource for BackupContent {
    async fn next(&self) -> Result<Option<BackupPart>> {
        loop {
            match self.piece().await? {
                Piece::Begin(part) => return Ok(Some(part)),
                Piece::Data(_) | Piece::End => {}
                Piece::Whole => return Ok(None),
            }
        }
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        match self.piece().await? {
            Piece::Data(data) => Ok(Some(data)),
            Piece::End => Ok(None),
            // Only asked for outside a part.
            Piece::Begin(_) | Piece::Whole => Err(interrupted(&ErrorKind::InvalidData.into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup_file::tests::write;

    #[tokio::test]
    async fn a_backup_comes_back_part_by_part_and_only_whole() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("backup");
        let code = || RecoveryCode::parse("000G-40R4-0M30-E209-185G-R38E-1YK8").unwrap();
        let files = |folder: &str| BackupPart::Files {
            folder: folder.to_owned(),
        };
        let long: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
        write(
            &path,
            &code(),
            &[
                (BackupPart::Database, &long),
                (files("a"), b"skipped"),
                (files("b"), b""),
            ],
        );

        let content = BackupContent::open(&path, code());
        assert_eq!(content.next().await.unwrap(), Some(BackupPart::Database));
        let mut read = Vec::new();
        while let Some(data) = content.read().await.unwrap() {
            read.extend(data);
        }
        assert_eq!(read, long);
        assert_eq!(content.next().await.unwrap(), Some(files("a")));
        assert_eq!(content.next().await.unwrap(), Some(files("b")));
        assert_eq!(content.read().await.unwrap(), None);
        assert_eq!(content.next().await.unwrap(), None);

        // A part that is there but damaged later never ends well.
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 1]).unwrap();
        let content = BackupContent::open(&path, code());
        assert!(content.next().await.unwrap().is_some());
        while let Ok(part) = content.next().await {
            assert!(
                part.is_some(),
                "a damaged file must not end like a whole one"
            );
        }

        let other = BackupContent::open(&path, RecoveryCode::random());
        assert!(other.next().await.is_err());
    }
}
