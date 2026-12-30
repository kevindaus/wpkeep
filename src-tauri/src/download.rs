use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use uuid::Uuid;
use wpkeep_core::contracts::{ErrorCode, FileSink, Result, WpKeepError};

/// A file that arrives from a site. It has another name next to its place
/// until it is complete, so that a cut download never looks like a whole file
/// and never replaces one.
pub struct Download {
    file: Arc<Mutex<Option<File>>>,
    part: PathBuf,
    target: PathBuf,
}

impl Download {
    pub fn to(target: &Path) -> Result<Self> {
        let mut name = target.file_name().unwrap_or_default().to_owned();
        name.push(format!(".{}.part", Uuid::new_v4().simple()));
        let part = target.with_file_name(name);
        let file = File::create_new(&part).map_err(|error| cannot_save(&error))?;
        Ok(Self {
            file: Arc::new(Mutex::new(Some(file))),
            part,
            target: target.to_owned(),
        })
    }

    /// Gives the file its name. Call this only once everything has arrived.
    pub fn finish(&self) -> Result<()> {
        let file = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(file) = file {
            file.sync_all().map_err(|error| cannot_save(&error))?;
        }
        fs::rename(&self.part, &self.target).map_err(|error| cannot_save(&error))
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        // Windows can't delete a file that is open.
        self.file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Gone already after `finish`.
        let _ = fs::remove_file(&self.part);
    }
}

#[async_trait]
impl FileSink for Download {
    async fn expect(&self, _: u64) -> Result<()> {
        Ok(())
    }

    async fn write(&self, data: Vec<u8>) -> Result<()> {
        let file = self.file.clone();
        let written = tokio::task::spawn_blocking(move || {
            match &mut *file.lock().unwrap_or_else(PoisonError::into_inner) {
                Some(file) => file.write_all(&data),
                None => Err(ErrorKind::NotFound.into()),
            }
        });
        written
            .await
            .map_err(|_| cannot_save(&ErrorKind::Other.into()))?
            .map_err(|error| cannot_save(&error))
    }
}

fn cannot_save(error: &std::io::Error) -> WpKeepError {
    let message = if error.kind() == ErrorKind::StorageFull {
        "This computer has no room for the file."
    } else {
        "WPKeep can't save the file there. Choose another folder."
    };
    WpKeepError::harmless(ErrorCode::StorageFailed, message)
}

/// The file's own name, without what a computer may refuse. The user can
/// change it before saving.
#[must_use]
pub fn usual_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    let refused = |c: char| c.is_control() || r#"<>:"\|?*"#.contains(c);
    let name = name.replace(refused, "_");
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() { "file" } else { name }.to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn only_a_complete_file_replaces_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("photo.jpg");
        fs::write(&target, "old").unwrap();

        let cut = Download::to(&target).unwrap();
        cut.write(b"ne".to_vec()).await.unwrap();
        drop(cut);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(names(folder.path()), ["photo.jpg"]);

        let whole = Download::to(&target).unwrap();
        whole.write(b"ne".to_vec()).await.unwrap();
        whole.write(b"w".to_vec()).await.unwrap();
        whole.finish().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(names(folder.path()), ["photo.jpg"]);

        let error = Download::to(&folder.path().join("missing/a"))
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::StorageFailed);
    }

    #[test]
    fn a_name_from_a_server_is_made_harmless() {
        assert_eq!(usual_name("wp-content/a b.txt"), "a b.txt");
        assert_eq!(usual_name("x/C:\\evil?.txt\n"), "C__evil_.txt_");
        assert_eq!(usual_name("..."), "file");
        assert_eq!(usual_name(""), "file");
    }
}
