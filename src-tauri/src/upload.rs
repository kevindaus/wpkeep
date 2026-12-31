use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{ErrorCode, FileSource, Result, WpKeepError};

const PIECE: u64 = 256 * 1024;

/// A file of this computer on its way to a site.
pub struct Upload {
    file: Arc<Mutex<File>>,
    size: u64,
}

impl Upload {
    pub fn from(path: &Path) -> Result<Self> {
        // Opening a pipe would wait forever.
        let about = path.metadata().map_err(|_| cannot_read())?;
        if !about.is_file() {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "WPKeep uploads files one by one. This isn't a file.",
            ));
        }
        let file = File::open(path).map_err(|_| cannot_read())?;
        Ok(Self {
            file: Arc::new(Mutex::new(file)),
            size: about.len(),
        })
    }
}

#[async_trait]
impl FileSource for Upload {
    fn size(&self) -> u64 {
        self.size
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        let file = self.file.clone();
        let read = tokio::task::spawn_blocking(move || {
            let mut data = Vec::new();
            let file = &mut *file.lock().unwrap_or_else(PoisonError::into_inner);
            file.take(PIECE).read_to_end(&mut data).map(|_| data)
        });
        let data = read
            .await
            .unwrap_or_else(|_| Err(ErrorKind::Other.into()))
            .map_err(|_| cannot_read())?;
        Ok((!data.is_empty()).then_some(data))
    }
}

fn cannot_read() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::StorageFailed,
        "WPKeep can't read this file on your computer.",
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_file_is_read_piece_by_piece() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("video.mp4");
        std::fs::write(&path, vec![7; 600_000]).unwrap();
        let upload = Upload::from(&path).unwrap();
        assert_eq!(upload.size(), 600_000);
        let mut read = Vec::new();
        while let Some(data) = upload.read().await.unwrap() {
            read.extend(data);
        }
        assert_eq!(read, vec![7; 600_000]);

        assert!(Upload::from(folder.path()).is_err());
        assert!(Upload::from(&folder.path().join("missing")).is_err());
    }
}
