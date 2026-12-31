use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use uuid::Uuid;
use wpkeep_core::contracts::{ErrorCode, Result, WpKeepError};

use crate::views::ChosenFileView;

/// Files of this computer that the user chose in a dialog or dropped on the
/// window. The interface only gets a random name for each, so it can never
/// upload a file that the user didn't choose.
#[derive(Default)]
pub struct ChosenFiles(Mutex<HashMap<Uuid, PathBuf>>);

impl ChosenFiles {
    pub fn add(&self, paths: Vec<PathBuf>) -> Vec<ChosenFileView> {
        let mut known = self.known();
        paths
            .into_iter()
            .map(|path| {
                let id = Uuid::new_v4();
                let view = describe(id, &path);
                known.insert(id, path);
                view
            })
            .collect()
    }

    pub fn path(&self, id: Uuid) -> Result<PathBuf> {
        self.known().get(&id).cloned().ok_or_else(|| {
            WpKeepError::harmless(ErrorCode::InvalidInput, "Choose this file again.")
        })
    }

    pub fn forget(&self, ids: &[Uuid]) {
        let mut known = self.known();
        for id in ids {
            known.remove(id);
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, PathBuf>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn describe(id: Uuid, path: &Path) -> ChosenFileView {
    let about = path.metadata().ok();
    let name = path.file_name().unwrap_or_default();
    ChosenFileView {
        id,
        name: name.to_string_lossy().into_owned(),
        size: about.as_ref().map_or(0, std::fs::Metadata::len),
        is_file: about.is_some_and(|about| about.is_file()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_chosen_files_can_be_found() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("photo.jpg");
        std::fs::write(&file, "123").unwrap();
        let chosen = ChosenFiles::default();
        let views = chosen.add(vec![file.clone(), folder.path().to_owned()]);
        assert_eq!((views[0].name.as_str(), views[0].size), ("photo.jpg", 3));
        assert_eq!((views[0].is_file, views[1].is_file), (true, false));

        assert_eq!(chosen.path(views[0].id).unwrap(), file);
        assert!(chosen.path(Uuid::new_v4()).is_err());
        chosen.forget(&[views[0].id]);
        assert!(chosen.path(views[0].id).is_err());
        assert!(chosen.path(views[1].id).is_ok());
    }
}
