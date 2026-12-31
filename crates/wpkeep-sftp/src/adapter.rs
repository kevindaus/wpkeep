use std::{
    collections::{BTreeMap, BTreeSet},
    pin::pin,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use wpkeep_core::{
    connections::HostKeys,
    contracts::{
        Adapter, AdapterKind, AdapterSession, AgentInstaller, Authentication, CapabilityId,
        CapabilityReport, CapabilityState, ConnectionProfile, Effect, ErrorCode, FileSource,
        IdentityStrength, InstallationIdentity, Operation, OperationId, Progress, Result,
        RunContext, Validate, WpKeepError,
    },
    operations::{
        FilePath, FileText, FilesChangeOutput, FilesDelete, FilesDeleteInput, FilesDeleteOutput,
        FilesDownload, FilesDownloadOutput, FilesInfo, FilesInfoOutput, FilesList, FilesListOutput,
        FilesMakeFolder, FilesMove, FilesMoveInput, FilesPutBack, FilesPutBackInput,
        FilesPutBackOutput, FilesRead, FilesReadPrivate, FilesUpload, FilesUploadInput, FilesWrite,
        FilesWriteInput, LARGEST_TEXT,
    },
};
use wpkeep_ssh::SshConnection;

use crate::{
    SftpSettings,
    agent::SftpInstaller,
    changes::{Changes, Expected, InUse, is_root},
    config_file::{database_hash, hex},
    files::{Files, start},
};

const NOT_POSSIBLE: &str = "WPKeep can't do this over SFTP.";
const SETTINGS_FILE: &str = "wp-config.php";
const TRANSFERS_AT_ONCE: usize = 2;
const LARGEST_SETTINGS_FILE: usize = 256 * 1024;

fn changes() -> [OperationId; 6] {
    [
        FilesWrite::ID,
        FilesUpload::ID,
        FilesMakeFolder::ID,
        FilesMove::ID,
        FilesDelete::ID,
        FilesPutBack::ID,
    ]
}

/// Works with the files of a site over SFTP.
pub struct SftpAdapter {
    host_keys: Arc<HostKeys>,
    handles: BTreeSet<OperationId>,
    in_use: InUse,
}

impl SftpAdapter {
    #[must_use]
    pub fn new(host_keys: Arc<HostKeys>) -> Self {
        Self {
            host_keys,
            handles: BTreeSet::from([
                FilesList::ID,
                FilesInfo::ID,
                FilesRead::ID,
                FilesReadPrivate::ID,
                FilesDownload::ID,
            ])
            .into_iter()
            .chain(changes())
            .collect(),
            in_use: InUse::default(),
        }
    }
}

#[async_trait]
impl Adapter for SftpAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::SFTP
    }

    fn handles(&self) -> &BTreeSet<OperationId> {
        &self.handles
    }

    fn check_settings(&self, settings: &BTreeMap<String, String>) -> Result<()> {
        SftpSettings::read(settings).map(|_| ())
    }

    async fn open(
        &self,
        profile: &ConnectionProfile,
        authentication: Arc<dyn Authentication>,
        context: &RunContext,
    ) -> Result<Box<dyn AdapterSession>> {
        let settings = SftpSettings::read(&profile.settings)?;
        let connection =
            SshConnection::open(profile, authentication.as_ref(), &self.host_keys, context).await?;
        context
            .limit(Effect::None, async {
                context.step("Starting SFTP. No command runs on the server.");
                let session = start(&connection).await?;
                // Asked for only now, because looking for the folder needs a
                // server that is trusted and a login that works.
                let Some(folder) = &settings.site_folder else {
                    return Err(WpKeepError::harmless(
                        ErrorCode::InvalidInput,
                        "The login works. Choose the site's folder to finish.",
                    ));
                };
                context.step(format!("Opening {folder}."));
                let files = Files::below(session, folder).await.map_err(as_a_setting)?;
                let user_is_root = settings.to.user == "root";
                Ok::<Box<dyn AdapterSession>, _>(Box::new(SftpSession {
                    installer: SftpInstaller {
                        files: files.clone(),
                        refused: user_is_root.then_some(is_root),
                    },
                    connection,
                    files,
                    handles: self.handles.clone(),
                    transfers: Semaphore::new(TRANSFERS_AT_ONCE),
                    is_root: user_is_root,
                    in_use: self.in_use.clone(),
                }))
            })
            .await
    }
}

/// Opening may only fail because of the connection or its settings.
fn as_a_setting(mut error: WpKeepError) -> WpKeepError {
    if matches!(
        error.code,
        ErrorCode::FilesystemError | ErrorCode::PermissionDenied
    ) {
        error.code = ErrorCode::InvalidInput;
        "This account can't open the site's folder. Check the folder in the connection."
            .clone_into(&mut error.message);
    }
    error
}

struct SftpSession {
    connection: SshConnection,
    files: Files,
    handles: BTreeSet<OperationId>,
    /// Hosts limit how much one account may transfer at once.
    transfers: Semaphore,
    is_root: bool,
    in_use: InUse,
    installer: SftpInstaller,
}

impl SftpSession {
    async fn read(&self, path: &str, may_be_private: bool) -> Result<FileText> {
        let file = self.files.open(path).await?;
        if file.is_private && !may_be_private {
            return Err(is_private_file());
        }
        if file.size > LARGEST_TEXT as u64 {
            return Err(WpKeepError::harmless(
                ErrorCode::InvalidInput,
                "WPKeep shows files up to 1 MB. Download this one instead.",
            ));
        }
        let bytes = file.read_start(LARGEST_TEXT).await?;
        // Zero bytes are valid UTF-8, but never part of a text.
        let text = str::from_utf8(bytes.expose())
            .ok()
            .filter(|text| !text.contains('\0'));
        Ok(FileText {
            text: text.map(str::to_owned),
            hash: hex(Sha256::digest(bytes.expose())),
        })
    }

    async fn download(&self, path: &str, context: &RunContext) -> Result<FilesDownloadOutput> {
        let sink = context.download.as_deref().ok_or_else(|| {
            WpKeepError::harmless(ErrorCode::InvalidInput, "This file has no place to go to.")
        })?;
        let _turn = self.transfers.acquire().await;
        let file = self.files.open(path).await?;
        if file.is_private {
            return Err(WpKeepError::harmless(
                ErrorCode::PermissionDenied,
                "This file can hold passwords or keys, so WPKeep doesn't copy it to this computer.",
            ));
        }
        sink.expect(file.size).await?;
        let mut hash = Sha256::new();
        let mut bytes = 0;
        let mut pieces = pin!(file.pieces(file.size));
        while let Some(piece) = pieces.next().await {
            let piece = piece?;
            hash.update(&piece);
            bytes += piece.len() as u64;
            sink.write(piece).await?;
            context.report(Progress {
                phase: "Downloading".to_owned(),
                done: Some(bytes),
                total: Some(file.size),
            });
        }
        if bytes != file.size {
            return Err(WpKeepError::harmless(
                ErrorCode::FilesystemError,
                "The file changed while WPKeep copied it. Try again.",
            ));
        }
        Ok(FilesDownloadOutput {
            bytes,
            hash: hex(hash.finalize()),
        })
    }
}

/// A text from the interface, sent like a file.
struct Text(Mutex<Option<Vec<u8>>>, u64);

impl Text {
    fn new(text: String) -> Self {
        let size = text.len() as u64;
        Self(Mutex::new(Some(text.into_bytes())), size)
    }
}

#[async_trait]
impl FileSource for Text {
    fn size(&self) -> u64 {
        self.1
    }

    async fn read(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.0.lock().ok().and_then(|mut text| text.take()))
    }
}

impl SftpSession {
    /// Stops by itself when the user cancels, so that nothing stays behind.
    async fn change(
        &self,
        operation: &OperationId,
        input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        if self.is_root {
            return Err(is_root());
        }
        let changes = Changes {
            files: self.files.clone(),
            history: context.history.clone().ok_or_else(not_valid)?,
            context: context.clone(),
            in_use: self.in_use.clone(),
        };
        if *operation == FilesWrite::ID {
            let FilesWriteInput { path, text, opened } = checked(input)?;
            let expected = opened
                .as_deref()
                .map_or(Expected::Nothing, Expected::Version);
            let text = Text::new(text);
            answer(changes.put(&path, &text, expected, false, None).await?)
        } else if *operation == FilesUpload::ID {
            let wanted: FilesUploadInput = checked(input)?;
            let source = context.upload.as_deref().ok_or_else(not_valid)?;
            let turn = async { Ok(self.transfers.acquire().await) };
            let _turn = context.limit(Effect::None, turn).await?;
            let expected = if wanted.replace {
                Expected::Any
            } else {
                Expected::Nothing
            };
            let put = changes.put(&wanted.path, source, expected, wanted.without_copy, None);
            answer(put.await?)
        } else if *operation == FilesMakeFolder::ID {
            let FilePath { path } = checked(input)?;
            if path.is_empty() {
                return Err(not_valid());
            }
            changes.make_folder(&path).await?;
            answer(FilesChangeOutput {})
        } else if *operation == FilesMove::ID {
            let FilesMoveInput { from, to } = checked(input)?;
            changes.move_to(&from, &to).await?;
            answer(FilesChangeOutput {})
        } else if *operation == FilesPutBack::ID {
            let wanted: FilesPutBackInput = checked(input)?;
            let old = changes.put_back(&wanted).await?;
            answer(FilesPutBackOutput { old })
        } else {
            let FilesDeleteInput { path, without_copy } = checked(input)?;
            let old = changes.delete(&path, without_copy).await?;
            answer(FilesDeleteOutput { old })
        }
    }
}

fn is_private_file() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::ConfirmationRequired,
        "This file can hold passwords or keys. Confirm that you want to see it.",
    )
}

#[async_trait]
impl AdapterSession for SftpSession {
    /// Files alone don't say which address a site has. What they can show is
    /// that WordPress is there, and which database it uses.
    async fn identify(&self, context: &RunContext) -> Result<InstallationIdentity> {
        let read = async {
            context.step("Looking for WordPress in the folder.");
            let settings = self.files.read_start(SETTINGS_FILE, LARGEST_SETTINGS_FILE);
            let database_hash = match settings.await {
                Ok(file) if file.expose().len() < LARGEST_SETTINGS_FILE => {
                    database_hash(file.expose())
                }
                // Its place or its rights can be unusual.
                Ok(_) => None,
                Err(error) if is_about_a_file(&error) => {
                    let core = self.files.info("wp-includes/version.php").await;
                    match core {
                        Ok(Some(_)) => None,
                        Err(error) if !is_about_a_file(&error) => return Err(error),
                        _ => return Err(no_wordpress()),
                    }
                }
                Err(error) => return Err(error),
            };
            Ok(InstallationIdentity {
                home_url: String::new(),
                database_hash,
                agent_id: None,
                strength: IdentityStrength::PathOnly,
            })
        };
        context.limit(Effect::None, read).await
    }

    async fn probe(
        &self,
        operations: &[OperationId],
        context: &RunContext,
    ) -> Result<Vec<CapabilityReport>> {
        // Reading any folder needs the same as reading the site's own.
        let looked = context
            .limit(Effect::None, self.files.list(""))
            .await
            .map(|_| ());
        let (state, reason) = match looked {
            Ok(()) => (CapabilityState::Supported, None),
            Err(error) if error.code == ErrorCode::PermissionDenied => {
                (CapabilityState::Denied, Some(error.message))
            }
            Err(error) if error.code == ErrorCode::Unsupported => {
                (CapabilityState::Unsupported, Some(error.message))
            }
            Err(error) if is_about_a_file(&error) => {
                (CapabilityState::Unavailable, Some(error.message))
            }
            Err(error) => return Err(error),
        };
        operations
            .iter()
            .map(|operation| {
                let (state, reason) = if self.is_root && changes().contains(operation) {
                    (CapabilityState::Denied, Some(is_root().message))
                } else if self.handles.contains(operation) {
                    (state, reason.clone())
                } else {
                    (CapabilityState::Unsupported, Some(NOT_POSSIBLE.to_owned()))
                };
                Ok(CapabilityReport {
                    capability: CapabilityId::try_from(operation.as_str().to_owned())
                        .map_err(|_| not_valid())?,
                    adapter: AdapterKind::SFTP,
                    state,
                    reason,
                    checked_at: OffsetDateTime::now_utc(),
                })
            })
            .collect()
    }

    async fn run(
        &self,
        operation: &OperationId,
        input: Value,
        context: &RunContext,
    ) -> Result<Value> {
        if changes().contains(operation) {
            return self.change(operation, input, context).await;
        }
        let run = async {
            if *operation == FilesList::ID {
                let (entries, has_more) = self.files.list(&path(input)?).await?;
                answer(FilesListOutput { entries, has_more })
            } else if *operation == FilesInfo::ID {
                let entry = self.files.info(&path(input)?).await?;
                answer(FilesInfoOutput { entry })
            } else if *operation == FilesRead::ID {
                answer(self.read(&path(input)?, false).await?)
            } else if *operation == FilesReadPrivate::ID {
                answer(self.read(&path(input)?, true).await?)
            } else if *operation == FilesDownload::ID {
                answer(self.download(&path(input)?, context).await?)
            } else {
                Err(WpKeepError::harmless(ErrorCode::Unsupported, NOT_POSSIBLE))
            }
        };
        context.limit(Effect::None, run).await
    }

    fn installer(&self) -> Option<&dyn AgentInstaller> {
        Some(&self.installer)
    }

    async fn close(&self) {
        self.connection.close().await;
    }
}

fn is_about_a_file(error: &WpKeepError) -> bool {
    matches!(
        error.code,
        ErrorCode::FilesystemError
            | ErrorCode::PermissionDenied
            | ErrorCode::PathOutsideRoot
            | ErrorCode::InvalidInput
    )
}

fn no_wordpress() -> WpKeepError {
    WpKeepError::harmless(
        ErrorCode::InvalidInput,
        "There is no WordPress site in this folder.",
    )
}

fn not_valid() -> WpKeepError {
    WpKeepError::harmless(ErrorCode::InvalidInput, "This request isn't valid.")
}

/// Checked here again, because everything depends on it.
fn path(input: Value) -> Result<String> {
    checked::<FilePath>(input).map(|wanted| wanted.path)
}

fn checked<T: DeserializeOwned + Validate>(input: Value) -> Result<T> {
    let wanted: T = serde_json::from_value(input).map_err(|_| not_valid())?;
    wanted.validate().map_err(|_| not_valid())?;
    Ok(wanted)
}

fn answer(output: impl Serialize) -> Result<Value> {
    serde_json::to_value(output).map_err(|_| {
        WpKeepError::harmless(
            ErrorCode::InvalidResponse,
            "The server sent an answer WPKeep doesn't understand.",
        )
    })
}
