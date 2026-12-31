//! Deletes a file or a folder with everything in it, without following links.

use futures_util::{StreamExt, stream};
use russh_sftp::{
    client::error::Error,
    protocol::{FileAttributes, SftpString},
};
use wpkeep_core::{
    contracts::{Effect, ErrorCode, Result, RunContext, WpKeepError},
    operations::FileKind,
};

use crate::{
    errors::{is_missing, may_have_changed},
    files::{Files, kind, rights, size},
};

const DELETIONS_AT_ONCE: usize = 8;
/// More than WordPress with many plugins has.
const MOST_DELETED: usize = 100_000;

/// One thing in a folder that is about to go.
pub struct Doomed {
    pub place: SftpString,
    pub path: Vec<u8>,
    pub kind: FileKind,
    pub rights: Option<u32>,
}

impl Doomed {
    /// Nothing for the thing that the user chose.
    fn folder(&self) -> Option<&[u8]> {
        let at = self.place.iter().rposition(|byte| *byte == b'/')?;
        (!self.path.is_empty()).then(|| &self.place[..at])
    }
}

/// Everything that has to go, with each folder before what is in it, and
/// how many bytes the files have. Links are never followed.
pub async fn walk(
    files: &Files,
    place: &SftpString,
    about: Option<&FileAttributes>,
) -> Result<(Vec<Doomed>, u64)> {
    let mut doomed = vec![Doomed {
        place: place.clone(),
        path: Vec::new(),
        kind: about.map_or(FileKind::Other, kind),
        rights: about.and_then(rights),
    }];
    let mut bytes = about.map_or(0, size);
    let mut at = 0;
    while let Some(folder) = doomed.get(at) {
        at += 1;
        if folder.kind != FileKind::Folder {
            continue;
        }
        let (place, path) = (folder.place.clone(), folder.path.clone());
        let (found, _) = files.read_folder(&place, MOST_DELETED).await?;
        for (name, mut about) in found {
            let place = place.join(&name);
            if about.permissions.is_none() {
                // Without its kind, a link could look like a folder.
                about = files.look(&place).await?.unwrap_or(about);
            }
            let separator: &[u8] = if path.is_empty() { b"" } else { b"/" };
            let kind = kind(&about);
            if kind == FileKind::File {
                bytes += about.size.unwrap_or(0);
            }
            doomed.push(Doomed {
                place,
                path: [&path, separator, name.as_bytes()].concat(),
                kind,
                rights: about.permissions.map(|rights| rights & 0o7777),
            });
        }
        if doomed.len() > MOST_DELETED {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "This folder holds more than 100,000 files. Delete the folders in it one by one.",
            ));
        }
    }
    Ok((doomed, bytes))
}

/// Goes from the innermost folder outwards. Only links themselves are
/// removed.
pub async fn remove_all(files: &Files, context: &RunContext, doomed: Vec<Doomed>) -> Result<()> {
    context.step("Deleting.");
    let mut removed = 0_usize;
    let outcome = remove_each(files, context, &doomed, &mut removed).await;
    outcome.map_err(|mut error| {
        if removed > 0 && error.effect == Effect::None {
            error.effect = Effect::Partial;
            if error.code != ErrorCode::Cancelled {
                error.code = ErrorCode::PartialFailure;
            }
            "Only a part of it was deleted. The rest is still there."
                .clone_into(&mut error.message);
        }
        error
    })
}

async fn remove_each(
    files: &Files,
    context: &RunContext,
    doomed: &[Doomed],
    removed: &mut usize,
) -> Result<()> {
    let mut rest = doomed;
    while let Some(last) = rest.last() {
        if context.cancel.is_cancelled() {
            return Err(WpKeepError::harmless(
                ErrorCode::Cancelled,
                "This was cancelled.",
            ));
        }
        if last.kind == FileKind::Folder {
            gone(files.session.rmdir(last.place.clone()).await)?;
            *removed += 1;
            rest = &rest[..rest.len() - 1];
            continue;
        }
        // Neighbours in the list are in the same folder, up to the next
        // folder.
        let folder = last.folder();
        let start = rest
            .iter()
            .rposition(|one| one.kind == FileKind::Folder || one.folder() != folder)
            .map_or(0, |at| at + 1);
        let (before, neighbours) = rest.split_at(start);
        // Someone could have put a link in the place of the folder.
        if let Some(folder) = folder {
            files.check_real(&SftpString::from(folder)).await?;
        }
        let places: Vec<_> = neighbours.iter().map(|file| file.place.clone()).collect();
        let mut answers = stream::iter(places)
            .map(|place| files.session.remove(place))
            .buffer_unordered(DELETIONS_AT_ONCE);
        let mut problem = Ok(());
        while let Some(answer) = answers.next().await {
            match gone(answer) {
                Ok(()) => *removed += 1,
                // The worst counts, because it says what is still certain.
                Err(error) if error.effect != Effect::None || problem.is_ok() => {
                    problem = Err(error);
                }
                Err(_) => {}
            }
        }
        problem?;
        rest = before;
    }
    Ok(())
}

/// Something that is gone already counts as removed.
fn gone<T>(answer: Result<T, Error>) -> Result<()> {
    match answer {
        Err(error) if !is_missing(&error) => Err(may_have_changed(&error)),
        _ => Ok(()),
    }
}
