//! Puts the WPKeep Agent on a site, and takes it off, inside the site's own
//! folder. ADR 31 has the reasons.

use std::{collections::BTreeMap, time::Duration};

use async_trait::async_trait;
use futures_util::{StreamExt, TryStreamExt, stream};
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpString};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use wpkeep_core::{
    contracts::{
        AgentBundle, AgentInstaller, Effect, ErrorCode, InstallMethod, InstallReceipt, Result,
        RunContext, Verification, WpKeepError,
    },
    operations::{FileKind, LARGEST_TEXT},
};
use wpkeep_ssh::{check_agent_file, check_agent_folder};

use crate::{
    config_file::hex,
    deletion::{remove_all, walk},
    errors::{changing_error, is_answer, is_missing, may_have_changed},
    files::{Files, Open, kind, rights},
};

/// The agent does nothing without it.
const SETTINGS: &str = "config.php";
/// What the agent saved, if it couldn't do so beside the website.
const SAVED: &[u8] = b"state/";
const FILES_AT_ONCE: usize = 8;
const PIECE: usize = 32 * 1024;
const TIDY_LIMIT: Duration = Duration::from_secs(30);

pub struct SftpInstaller {
    pub files: Files,
    /// The user of this login may only look.
    pub refused: Option<fn() -> WpKeepError>,
}

impl SftpInstaller {
    fn check(&self) -> Result<()> {
        self.refused.map_or(Ok(()), |error| Err(error()))
    }

    fn folder(&self, name: &str) -> Result<SftpString> {
        check_agent_folder(name)?;
        Ok(self.files.root.join(name))
    }

    /// Refuses a folder that is there already.
    async fn make_folder(&self, place: SftpString) -> Result<()> {
        let session = &self.files.session;
        let made = session.mkdir(place, FileAttributes::empty()).await;
        made.map(|_| ()).map_err(|error| may_have_changed(&error))
    }

    async fn send(&self, folder: &SftpString, bundle: &AgentBundle) -> Result<()> {
        for file in bundle.files.keys() {
            check_agent_file(file)?;
        }
        let source = folder.join("src");
        self.make_folder(source.clone()).await?;
        for folder in [folder, &source] {
            self.open_to_php(folder, 0o755).await?;
        }
        let first: Vec<_> = bundle
            .files
            .iter()
            .filter(|(file, _)| *file != SETTINGS)
            .map(|(file, content)| self.save(folder.join(file), content))
            .collect();
        stream::iter(first)
            .buffer_unordered(FILES_AT_ONCE)
            .try_collect::<()>()
            .await?;
        match bundle.files.get(SETTINGS) {
            Some(content) => self.save(folder.join(SETTINGS), content).await,
            None => Ok(()),
        }
    }

    async fn save(&self, place: SftpString, content: &[u8]) -> Result<()> {
        let session = &self.files.session;
        // Nothing that is there is opened.
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let rights = FileAttributes {
            permissions: Some(0o644),
            ..FileAttributes::empty()
        };
        let failed = |error| changing_error(&error);
        let opened = session.open(place.clone(), flags, rights).await;
        let open = Open::new(session.clone(), opened.map_err(failed)?.handle);
        let mut at = 0;
        for piece in content.chunks(PIECE) {
            let written = session.write(open.handle.clone(), at, piece.to_vec());
            written.await.map_err(failed)?;
            at += piece.len() as u64;
        }
        open.close().await.map_err(failed)?;
        self.open_to_php(&place, 0o644).await
    }

    /// PHP may run as another user, and some hosts refuse PHP files that a
    /// group can change. Nothing in these files is secret.
    async fn open_to_php(&self, place: &SftpString, wanted: u32) -> Result<()> {
        let Some(now) = self.files.look(place).await?.as_ref().and_then(rights) else {
            return Ok(());
        };
        if now & 0o777 == wanted {
            return Ok(());
        }
        let wanted = FileAttributes {
            permissions: Some((now & 0o7000) | wanted),
            ..FileAttributes::empty()
        };
        match self.files.session.setstat(place.clone(), wanted).await {
            // Pairing shows whether the agent works all the same.
            Err(error) if !is_answer(&error) => Err(changing_error(&error)),
            _ => Ok(()),
        }
    }

    /// Never follows a link, and switches the agent off first.
    async fn delete(&self, folder: &SftpString, context: &RunContext) -> Result<()> {
        let Some(about) = self.files.look(folder).await? else {
            return Ok(());
        };
        if kind(&about) != FileKind::Folder {
            return Err(WpKeepError::harmless(
                ErrorCode::FilesystemError,
                "Something else is in the place of the agent's folder.",
            ));
        }
        let settings = self.files.session.remove(folder.join(SETTINGS)).await;
        let was_on = match settings {
            Ok(_) => true,
            Err(error) if is_missing(&error) => false,
            Err(error) => return Err(may_have_changed(&error)),
        };
        let delete = async {
            let (doomed, _) = walk(&self.files, folder, Some(&about)).await?;
            remove_all(&self.files, context, doomed).await
        };
        delete.await.map_err(|mut error| {
            if was_on && error.effect == Effect::None {
                error.effect = Effect::Partial;
            }
            error
        })
    }
}

#[async_trait]
impl AgentInstaller for SftpInstaller {
    fn method(&self) -> InstallMethod {
        InstallMethod::Sftp
    }

    async fn install(&self, bundle: &AgentBundle, context: &RunContext) -> Result<InstallReceipt> {
        self.check()?;
        let folder = self.folder(&bundle.folder)?;
        context.step(format!("Making the folder {}.", bundle.folder));
        let make = self.make_folder(folder.clone());
        context.limit(Effect::Unknown, make).await?;

        context.step("Uploading the agent.");
        let send = self.send(&folder, bundle);
        if let Err(mut error) = context.limit(Effect::Partial, send).await {
            // The usual limits may be over, which is why this has its own.
            let own = RunContext::new(context.run_id, Instant::now() + TIDY_LIMIT);
            let tidy = own.limit(Effect::Partial, self.delete(&folder, &own)).await;
            error.effect = match tidy {
                Ok(()) => Effect::None,
                Err(_) => Effect::Partial,
            };
            return Err(error);
        }
        Ok(InstallReceipt {
            agent_id: bundle.agent_id,
            folder: bundle.folder.clone(),
        })
    }

    async fn verify(&self, receipt: &InstallReceipt, context: &RunContext) -> Result<Verification> {
        let folder = self.folder(&receipt.folder)?;
        let look = async {
            let about = self.files.look(&folder).await?;
            let (found, _) = walk(&self.files, &folder, about.as_ref()).await?;
            let found: Vec<_> = found
                .into_iter()
                .filter(|one| one.kind != FileKind::Folder && !one.path.starts_with(SAVED))
                .collect();
            let hashes = found.into_iter().map(|one| async move {
                // Anything but a file has no hash, and so never fits.
                let hash = if one.kind == FileKind::File {
                    let file = self.files.open_at(one.place).await?;
                    let content = file.read_start(LARGEST_TEXT).await?;
                    hex(Sha256::digest(content.expose()))
                } else {
                    String::new()
                };
                Ok((String::from_utf8_lossy(&one.path).into_owned(), hash))
            });
            stream::iter(hashes.collect::<Vec<_>>())
                .buffer_unordered(FILES_AT_ONCE)
                .try_collect::<BTreeMap<_, _>>()
                .await
        };
        let hashes = context.limit(Effect::None, look).await?;
        Ok(Verification::Hashes(hashes))
    }

    async fn uninstall(&self, receipt: &InstallReceipt, context: &RunContext) -> Result<()> {
        self.check()?;
        let folder = self.folder(&receipt.folder)?;
        context.step(format!("Deleting the folder {}.", receipt.folder));
        let delete = self.delete(&folder, context);
        context.limit(Effect::Unknown, delete).await
    }
}
